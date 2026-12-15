//! 同步查詢端點。

use std::time::{Duration, Instant};

use chewing::conversion::remote::RemoteRequest;
use log::debug;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

use crate::protocol::{ENDPOINT, INPUT_METHOD, build_text, parse_reply};

/// 用戶端設定。
#[derive(Debug, Clone)]
pub struct GoogleClientConfig {
    /// 端點網址。
    pub endpoint: String,
    /// 單次查詢的時間上限。
    pub timeout: Duration,
}

impl Default for GoogleClientConfig {
    fn default() -> Self {
        GoogleClientConfig {
            endpoint: ENDPOINT.into(),
            timeout: Duration::from_secs(1),
        }
    }
}

/// 查詢失敗的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    /// 無法連線，或連線中途斷開。
    Network,
    /// 超過時間上限。
    Timeout,
    /// 被端點拒絕（HTTP 403 或 429）。
    Blocked(u16),
    /// 回應不是預期的格式，端點可能已經改版。
    Protocol,
}

/// 保持連線的同步查詢器。
#[derive(Debug)]
pub struct Fetcher {
    agent: Agent,
    endpoint: String,
}

impl Fetcher {
    /// 建立查詢器，不會立即連線。
    pub fn new(config: &GoogleClientConfig) -> Fetcher {
        let agent = Agent::config_builder()
            .timeout_global(Some(config.timeout))
            .http_status_as_error(false)
            .user_agent("Mozilla/5.0")
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into();
        Fetcher {
            agent,
            endpoint: config.endpoint.clone(),
        }
    }

    /// 查詢一段音節的用字。
    ///
    /// 端點沒有可用的候選，或字數與音節數不同時回傳 `Ok(None)`。
    pub fn fetch(&self, req: &RemoteRequest) -> Result<Option<String>, FetchError> {
        let start = Instant::now();
        let result = self.fetch_inner(req);
        // 記錄檔不可出現使用者輸入的內容
        debug!(
            "cloud fetch: syllables={} elapsed={:?} result={}",
            req.pinyin.len(),
            start.elapsed(),
            match &result {
                Ok(Some(_)) => "text".to_owned(),
                Ok(None) => "none".to_owned(),
                Err(error) => format!("{error:?}"),
            }
        );
        result
    }

    fn fetch_inner(&self, req: &RemoteRequest) -> Result<Option<String>, FetchError> {
        let mut response = self
            .agent
            .get(&self.endpoint)
            .query("text", build_text(req))
            .query("itc", INPUT_METHOD)
            .query("num", "1")
            .query("cp", "0")
            .query("cs", "1")
            .query("ie", "utf-8")
            .query("oe", "utf-8")
            .call()
            .map_err(map_error)?;
        let status = response.status().as_u16();
        // 讀完內容才能沿用連線
        let body = response.body_mut().read_to_string().map_err(map_error)?;
        match status {
            200 => parse_reply(&body, req.pinyin.len()),
            403 | 429 => Err(FetchError::Blocked(status)),
            _ => Err(FetchError::Protocol),
        }
    }
}

fn map_error(error: ureq::Error) -> FetchError {
    match error {
        ureq::Error::Timeout(_) => FetchError::Timeout,
        _ => FetchError::Network,
    }
}

#[cfg(test)]
mod tests {
    use chewing::conversion::remote::RemoteRequest;

    use super::{FetchError, Fetcher};
    use crate::test_server::{Reply, TestServer, query};

    fn req() -> RemoteRequest {
        RemoteRequest {
            pinyin: vec!["kao".into(), "shi".into()],
            context: "我要".into(),
        }
    }

    #[test]
    fn fetch_sends_expected_query() {
        let server = TestServer::start(vec![]);
        let fetcher = Fetcher::new(&server.config());
        assert_eq!(Some("中中".into()), fetcher.fetch(&req()).unwrap());

        let request = &server.requests()[0];
        assert_eq!("|%E6%88%91%E8%A6%81,kao'shi", query(request, "text"));
        for (name, value) in [
            ("itc", "zh-hant-t-i0-pinyin"),
            ("num", "1"),
            ("cp", "0"),
            ("cs", "1"),
            ("ie", "utf-8"),
            ("oe", "utf-8"),
        ] {
            assert_eq!(value, query(request, name), "{name}");
        }
        assert!(!request.to_lowercase().contains("\r\ncookie:"));
        assert!(!request.to_lowercase().contains("chewing"));
    }

    #[test]
    fn connection_is_reused() {
        let server = TestServer::start(vec![]);
        let fetcher = Fetcher::new(&server.config());
        fetcher.fetch(&req()).unwrap();
        fetcher.fetch(&req()).unwrap();
        assert_eq!(1, server.connections());
    }

    #[test]
    fn status_codes_are_mapped() {
        let server = TestServer::start(vec![
            Reply::Status(429, "slow down"),
            Reply::Status(403, ""),
            Reply::Status(500, ""),
        ]);
        let fetcher = Fetcher::new(&server.config());
        assert!(matches!(
            fetcher.fetch(&req()),
            Err(FetchError::Blocked(429))
        ));
        assert!(matches!(
            fetcher.fetch(&req()),
            Err(FetchError::Blocked(403))
        ));
        assert!(matches!(fetcher.fetch(&req()), Err(FetchError::Protocol)));
    }

    #[test]
    fn slow_server_is_timeout() {
        let mut config = TestServer::start(vec![Reply::Hang]).config();
        config.timeout = std::time::Duration::from_millis(200);
        assert_eq!(
            Err(FetchError::Timeout),
            Fetcher::new(&config).fetch(&req())
        );
    }

    #[test]
    fn unreachable_server_is_network_error() {
        let mut config = TestServer::start(vec![]).config();
        config.endpoint = "http://127.0.0.1:9/request".into();
        config.timeout = std::time::Duration::from_secs(5);
        assert!(matches!(
            Fetcher::new(&config).fetch(&req()),
            Err(FetchError::Network)
        ));
    }
}
