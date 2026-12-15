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
        lock(&self.shared.queue).requests.push_back(req);
        self.shared.wake.notify_one();
    }

    fn retain(&self, wanted: &[RemoteRequest]) {
        let mut queue = lock(&self.shared.queue);
        let (kept, obsolete): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut queue.requests)
            .into_iter()
            .partition(|req| wanted.contains(req));
        queue.requests = kept;
        queue
            .replies
            .extend(obsolete.into_iter().map(|request| RemoteReply {
                request,
                text: None,
            }));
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
            let has_text = text.as_ref().is_some_and(|text| !text.is_empty());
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

/// 查無可用結果時回傳空字串，查詢失敗時回傳 `None`。
fn fetch(fetcher: &Fetcher, breaker: &mut Breaker, request: &RemoteRequest) -> Option<String> {
    let mut result = fetcher.fetch(request);
    if result == Err(FetchError::Network) {
        // 閒置一陣子後伺服器會關閉連線，重新連線即可，不算失敗
        result = fetcher.fetch(request);
    }
    match result {
        Ok(text) => {
            breaker.success();
            Some(text.unwrap_or_default())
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
            assert!(start.elapsed() < Duration::from_secs(30), "逾時：{what}");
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

    /// 與核心相同的順序：先告知需要的請求，再送出新的。
    fn submit(client: &GoogleClient, pinyin: &str) {
        client.retain(&[req(pinyin)]);
        client.request(req(pinyin));
    }

    /// 在第一筆還沒回應時依序輸入 `typed`，回傳伺服器收到的內容與是否得到文字。
    fn type_faster_than_network(typed: &[&str]) -> (Vec<String>, Vec<(RemoteRequest, bool)>) {
        let (client, server, _) = start(vec![Reply::Delayed(Duration::from_millis(200))]);
        submit(&client, typed[0]);
        wait_until("第一筆", || server.requests().len() == 2);
        for pinyin in &typed[1..] {
            submit(&client, pinyin);
        }
        let replies = receive(&client, typed.len());
        let answered = replies
            .into_iter()
            .map(|r| (r.request, r.text.is_some()))
            .collect();
        (server.texts(), answered)
    }

    #[test]
    fn burst_sends_only_latest() {
        let typed = ["shi", "shi a", "shi a b", "shi a b c", "shi a b c d"];
        let (sent, answered) = type_faster_than_network(&typed);
        assert_eq!(vec!["ni'hao", "shi", "shi'a'b'c'd"], sent);
        for (request, has_text) in answered {
            let expected = request == req(typed[0]) || request == req(typed[4]);
            assert_eq!(expected, has_text, "{request:?}");
        }
    }

    #[test]
    fn inserting_in_the_middle_sends_only_latest() {
        let typed = ["ta qu", "ta zai qu", "ta zai jia qu", "ta zai jia li qu"];
        let (sent, _) = type_faster_than_network(&typed);
        assert_eq!(vec!["ni'hao", "ta'qu", "ta'zai'jia'li'qu"], sent);
    }

    #[test]
    fn wanted_requests_are_all_sent() {
        // 同一句的兩段，前段的拼音剛好是後段的開頭
        let (client, server, _) = start(vec![Reply::Delayed(Duration::from_millis(200))]);
        submit(&client, "shi a");
        wait_until("第一筆", || server.requests().len() == 2);
        let wanted = [req("xie xie ni"), req("xie xie ni men")];
        client.retain(&wanted);
        for request in wanted {
            client.request(request);
        }
        assert!(receive(&client, 3).iter().all(|r| r.text.is_some()));
    }

    #[test]
    fn unusable_result_is_an_empty_reply() {
        let (client, _server, notified) = start(vec![Reply::Status(
            200,
            r#"["SUCCESS",[["ye'ti",["yeti"],[],{}]]]"#,
        )]);
        client.request(req("ye ti"));
        assert_eq!(Some(""), receive(&client, 1)[0].text.as_deref());
        thread::sleep(Duration::from_millis(50));
        assert_eq!(
            0,
            notified.load(Ordering::SeqCst),
            "畫面不會改變，不需要通知"
        );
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
        let (client, server, notified) = start(vec![Reply::Delayed(Duration::from_secs(1))]);
        client.request(req("jin tian"));
        wait_until("請求送達", || server.requests().len() == 2);
        let start = Instant::now();
        drop(client);
        assert!(start.elapsed() < Duration::from_millis(500));
        thread::sleep(Duration::from_millis(1500));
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
