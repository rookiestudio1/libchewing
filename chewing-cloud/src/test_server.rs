//! 測試用的本機假伺服器。

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use crate::GoogleClientConfig;

pub(crate) enum Reply {
    Status(u16, &'static str),
    /// 依收到的音節數回傳同樣數量的「中」。
    Echo,
    /// 先等待再依音節數回應。
    Delayed(Duration),
    /// 收下請求後不回應。
    Hang,
    /// 收下請求後直接關閉連線。
    CloseBeforeReply,
}

/// 依序以指定的內容回應，用完後一律使用 [`Reply::Echo`]。
pub(crate) struct TestServer {
    port: u16,
    connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl TestServer {
    pub(crate) fn start(replies: Vec<Reply>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(vec![]));
        let replies = Arc::new(Mutex::new(replies.into_iter()));
        let seen = requests.clone();
        let connections = Arc::new(AtomicUsize::new(0));
        let opened = connections.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                opened.fetch_add(1, Ordering::SeqCst);
                let (seen, replies) = (seen.clone(), replies.clone());
                thread::spawn(move || serve(stream, &seen, &replies));
            }
        });
        TestServer {
            port,
            connections,
            requests,
        }
    }
    pub(crate) fn config(&self) -> GoogleClientConfig {
        GoogleClientConfig {
            endpoint: format!("http://127.0.0.1:{}/request", self.port),
            // 放寬時間，避免電腦忙碌時誤判。測試逾時的項目自行改短
            timeout: Duration::from_secs(10),
        }
    }
    /// 至今建立過的連線數。
    pub(crate) fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
    /// 收到的請求，每筆為完整的請求行與標頭。
    pub(crate) fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
    /// 收到的 `text` 參數，依序排列。
    pub(crate) fn texts(&self) -> Vec<String> {
        self.requests().iter().map(|r| query(r, "text")).collect()
    }
}

/// 取出請求行中的查詢參數並解碼一次。
pub(crate) fn query(request: &str, name: &str) -> String {
    let line = request.lines().next().unwrap();
    let (_, query) = line.split(' ').nth(1).unwrap().split_once('?').unwrap();
    let value = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .unwrap_or_else(|| panic!("缺少參數 {name}：{line}"))
        .1;
    let mut bytes = vec![];
    let mut rest = value.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'%' {
            let hex = std::str::from_utf8(&tail[..2]).unwrap();
            bytes.push(u8::from_str_radix(hex, 16).unwrap());
            rest = &tail[2..];
        } else {
            bytes.push(if b == b'+' { b' ' } else { b });
            rest = tail;
        }
    }
    String::from_utf8(bytes).unwrap()
}

fn serve(
    mut stream: TcpStream,
    seen: &Mutex<Vec<String>>,
    replies: &Mutex<std::vec::IntoIter<Reply>>,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut request = String::new();
        loop {
            match reader.read_line(&mut request) {
                Ok(0) | Err(_) => return,
                Ok(_) if request.ends_with("\r\n\r\n") => break,
                Ok(_) => {}
            }
        }
        let text = query(&request, "text");
        seen.lock().unwrap().push(request);
        let reply = replies.lock().unwrap().next().unwrap_or(Reply::Echo);
        let (status, body) = match reply {
            Reply::Status(status, body) => (status, body.to_owned()),
            Reply::Echo => (200, echo(&text)),
            Reply::Delayed(delay) => {
                thread::sleep(delay);
                (200, echo(&text))
            }
            Reply::Hang => {
                thread::sleep(Duration::from_secs(30));
                return;
            }
            Reply::CloseBeforeReply => return,
        };
        let head = format!(
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        if stream.write_all((head + &body).as_bytes()).is_err() {
            return;
        }
    }
}

fn echo(text: &str) -> String {
    let pinyin = text.rsplit(',').next().unwrap();
    let count = pinyin.split('\'').count();
    format!(
        r#"["SUCCESS",[["{pinyin}",["{}"],[],{{}}]]]"#,
        "中".repeat(count)
    )
}
