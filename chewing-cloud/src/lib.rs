//! 新酷音的選用元件：以 Google 輸入工具的端點決定整句用字。
//!
//! 啟用後，使用者正在輸入的讀音與組字區內的前文會傳送給 Google。
//! 端點沒有公開文件，隨時可能失效；失效時由核心改用本機結果。
//!
//! # 記錄檔
//!
//! 這個套件本身的記錄不含使用者輸入的內容，但使用的 HTTP 套件會記錄完整網址，
//! 其中就有讀音與前文。使用這個套件的程式**必須**在自己的記錄器中套用
//! [`is_log_safe`]，丟棄不安全的記錄。

pub use self::client::GoogleClient;
pub use self::fetcher::{FetchError, Fetcher, GoogleClientConfig};
pub use self::protocol::{ENDPOINT, INPUT_METHOD};

mod breaker;
mod client;
mod fetcher;
mod protocol;
#[cfg(test)]
mod test_server;

/// 這筆記錄是否確定不含使用者輸入的內容。
///
/// HTTP 套件在 `info` 以下的等級會記錄完整網址與傳輸內容，而且無法關閉，
/// 所以不論等級一律排除。
pub fn is_log_safe(metadata: &log::Metadata) -> bool {
    !metadata.target().starts_with("ureq")
}
