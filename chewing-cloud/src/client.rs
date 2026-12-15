//! 在背景查詢的非同步用戶端。

use std::{
    collections::VecDeque,
    fmt::Debug,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Instant,
};

use chewing::conversion::remote::{RemoteConverter, RemoteReply, RemoteRequest};
use log::{debug, warn};

use crate::{FetchError, Fetcher, GoogleClientConfig, breaker::Breaker};

/// 以背景執行緒查詢端點的用戶端。
///
/// 捨棄時立即返回，不等待進行中的查詢，而且之後保證不會再呼叫通知函式。
pub struct GoogleClient {
    shared: Arc<Shared>,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    /// 用戶端捨棄後為 `None`。呼叫通知函式時持有這把鎖，確保捨棄之後不再呼叫。
    notify: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

#[derive(Default)]
struct Queue {
    requests: VecDeque<RemoteRequest>,
    replies: VecDeque<RemoteReply>,
    stopped: bool,
}

/// 通知函式恐慌時鎖會中毒，但其中的資料仍然完整，不應連帶讓輸入法當掉。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl GoogleClient {
    /// 建立用戶端並開始預熱連線。
    ///
    /// 收到文字時會在背景執行緒呼叫 `notify`。裡面只能把訊息轉給前端的執行緒，
    /// 不可以捨棄這個用戶端。
    pub fn new(
        config: GoogleClientConfig,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> GoogleClient {
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            notify: Mutex::new(Some(Box::new(notify))),
        });
        let worker = shared.clone();
        let spawned = thread::Builder::new()
            .name("chewing-cloud".into())
            .spawn(move || worker.run(&config));
        if let Err(error) = spawned {
            // 沒有背景執行緒就不會有任何回應，等同離線
            warn!("unable to start cloud worker: {error}");
        }
        GoogleClient { shared }
    }
}

impl Debug for GoogleClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 不可輸出排隊中的內容
        f.debug_struct("GoogleClient").finish_non_exhaustive()
    }
}

impl Drop for GoogleClient {
    fn drop(&mut self) {
        let mut queue = lock(&self.shared.queue);
        queue.stopped = true;
        queue.requests.clear();
        drop(queue);
        self.shared.wake.notify_one();
        lock(&self.shared.notify).take();
    }
}

impl RemoteConverter for GoogleClient {
    fn request(&self, req: RemoteRequest) {
        let mut queue = lock(&self.shared.queue);
        // 打字比網路快時，只有最新的內容還有用
        let (outdated, kept): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut queue.requests)
            .into_iter()
            .partition(|old| old.context == req.context && req.pinyin.starts_with(&old.pinyin));
        queue.requests = kept;
        queue
            .replies
            .extend(outdated.into_iter().map(|request| RemoteReply {
                request,
                text: None,
            }));
        queue.requests.push_back(req);
        drop(queue);
        self.shared.wake.notify_one();
    }

    fn try_recv(&self) -> Option<RemoteReply> {
        lock(&self.shared.queue).replies.pop_front()
    }
}

impl Shared {
    fn run(&self, config: &GoogleClientConfig) {
        let fetcher = Fetcher::new(config);
        let mut breaker = Breaker::new();
        // 以固定內容預先建立連線，第一次轉換才不必等待交握
        let _ = fetcher.fetch(&RemoteRequest {
            pinyin: vec!["ni".into(), "hao".into()],
            context: String::new(),
        });
        while let Some(request) = self.next_request() {
            let text = if breaker.allow(Instant::now()) {
                fetch(&fetcher, &mut breaker, &request)
            } else {
                None
            };
            let has_text = text.is_some();
            lock(&self.queue)
                .replies
                .push_back(RemoteReply { request, text });
            if has_text && let Some(notify) = lock(&self.notify).as_ref() {
                notify();
            }
        }
        debug!("cloud worker stopped");
    }

    /// 等待下一個請求，用戶端捨棄後回傳 `None`。
    fn next_request(&self) -> Option<RemoteRequest> {
        let mut queue = lock(&self.queue);
        loop {
            if queue.stopped {
                return None;
            }
            if let Some(request) = queue.requests.pop_front() {
                return Some(request);
            }
            queue = self
                .wake
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn fetch(fetcher: &Fetcher, breaker: &mut Breaker, request: &RemoteRequest) -> Option<String> {
    let mut result = fetcher.fetch(request);
    if result == Err(FetchError::Network) {
        // 閒置一陣子後伺服器會關閉連線，重新連線即可，不算失敗
        result = fetcher.fetch(request);
    }
    match result {
        Ok(text) => {
            breaker.success();
            text
        }
        Err(error) => {
            let hard = matches!(error, FetchError::Blocked(_) | FetchError::Protocol);
            breaker.failure(Instant::now(), hard);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    use chewing::conversion::remote::{RemoteConverter, RemoteReply, RemoteRequest};

    use super::GoogleClient;
    use crate::test_server::{Reply, TestServer};

    fn req(pinyin: &str) -> RemoteRequest {
        RemoteRequest {
            pinyin: pinyin.split(' ').map(String::from).collect(),
            context: String::new(),
        }
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "逾時：{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// 建立用戶端並等到預熱完成。`replies` 從預熱之後的第一個請求開始使用。
    fn start(replies: Vec<Reply>) -> (GoogleClient, TestServer, Arc<AtomicUsize>) {
        let mut all = vec![Reply::Echo];
        all.extend(replies);
        let server = TestServer::start(all);
        let notified = Arc::new(AtomicUsize::new(0));
        let counter = notified.clone();
        let client = GoogleClient::new(server.config(), move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        wait_until("預熱", || server.requests().len() == 1);
        (client, server, notified)
    }

    fn receive(client: &GoogleClient, count: usize) -> Vec<RemoteReply> {
        let mut replies = vec![];
        wait_until("回應", || {
            replies.extend(client.try_recv());
            replies.len() == count
        });
        replies
    }

    #[test]
    fn replies_and_notifies() {
        let (client, server, notified) = start(vec![]);
        assert_eq!(vec!["ni'hao"], server.texts(), "預熱只能使用固定內容");
        client.request(req("jin tian"));
        let replies = receive(&client, 1);
        assert_eq!(req("jin tian"), replies[0].request);
        assert_eq!(Some("中中"), replies[0].text.as_deref());
        wait_until("通知", || notified.load(Ordering::SeqCst) == 1);
    }

    #[test]
    fn burst_sends_only_latest() {
        let (client, server, _) = start(vec![Reply::Delayed(Duration::from_millis(200))]);
        let typed = ["shi", "shi a", "shi a b", "shi a b c", "shi a b c d"];
        client.request(req(typed[0]));
        wait_until("第一筆", || server.requests().len() == 2);
        for pinyin in &typed[1..] {
            client.request(req(pinyin));
        }
        let mut replies = receive(&client, 5);
        assert_eq!(vec!["ni'hao", "shi", "shi'a'b'c'd"], server.texts());
        replies.sort_by_key(|r| r.request.pinyin.len());
        let answered: Vec<bool> = replies.iter().map(|r| r.text.is_some()).collect();
        assert_eq!(vec![true, false, false, false, true], answered);
    }

    #[test]
    fn unrelated_requests_are_all_sent() {
        let (client, server, _) = start(vec![Reply::Delayed(Duration::from_millis(200))]);
        client.request(req("shi a"));
        wait_until("第一筆", || server.requests().len() == 2);
        client.request(req("ming tian"));
        client.request(RemoteRequest {
            context: "我".into(),
            ..req("ming tian hao")
        });
        assert!(receive(&client, 3).iter().all(|r| r.text.is_some()));
    }

    #[test]
    fn stale_connection_is_retried_once() {
        let (client, server, _) = start(vec![Reply::CloseBeforeReply]);
        client.request(req("jin tian"));
        assert_eq!(Some("中中"), receive(&client, 1)[0].text.as_deref());
        assert_eq!(vec!["ni'hao", "jin'tian", "jin'tian"], server.texts());
    }

    #[test]
    fn blocked_client_stops_asking() {
        let (client, server, notified) = start(vec![Reply::Status(429, "")]);
        for _ in 0..3 {
            client.request(req("jin tian"));
            assert_eq!(None, receive(&client, 1)[0].text);
        }
        assert_eq!(2, server.requests().len());
        assert_eq!(0, notified.load(Ordering::SeqCst), "沒有文字不需要通知");
    }

    #[test]
    fn drop_returns_quickly_and_silences_notify() {
        let (client, server, notified) = start(vec![Reply::Delayed(Duration::from_millis(300))]);
        client.request(req("jin tian"));
        wait_until("請求送達", || server.requests().len() == 2);
        let start = Instant::now();
        drop(client);
        assert!(start.elapsed() < Duration::from_millis(100));
        thread::sleep(Duration::from_millis(600));
        assert_eq!(0, notified.load(Ordering::SeqCst));
    }

    /// 收集所有套件的記錄，並套用使用端必須套用的過濾。
    struct Recorder(Mutex<String>);

    impl log::Log for Recorder {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            crate::is_log_safe(metadata)
        }
        fn log(&self, record: &log::Record) {
            if !self.enabled(record.metadata()) {
                return;
            }
            let line = format!("{} {}\n", record.target(), record.args());
            self.0.lock().unwrap().push_str(&line);
        }
        fn flush(&self) {}
    }

    static RECORDER: Recorder = Recorder(Mutex::new(String::new()));

    #[test]
    fn logs_contain_no_input() {
        log::set_logger(&RECORDER).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        // 只在這個測試使用的內容，不會與同時執行的測試混淆
        let (client, _server, _) = start(vec![
            Reply::Status(200, r#"["SUCCESS",[["x",["壯狂"],[],{}]]]"#),
            Reply::Status(500, "zhuang'kuang"),
        ]);
        for _ in 0..2 {
            client.request(RemoteRequest {
                context: "犇驫".into(),
                ..req("zhuang kuang")
            });
            receive(&client, 1);
        }
        let logs = RECORDER.0.lock().unwrap().clone();
        assert!(logs.contains("syllables=2"), "應留有可供除錯的記錄");
        for secret in [
            "zhuang",
            "kuang",
            "犇",
            "驫",
            "E7%8A%87",
            "E7%258A%2587",
            "壯狂",
        ] {
            let leaked: Vec<_> = logs.lines().filter(|l| l.contains(secret)).collect();
            assert!(leaked.is_empty(), "{secret}：{leaked:#?}");
        }
    }
}
