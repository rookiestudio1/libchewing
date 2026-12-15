//! 新酷音的選用元件：以 Google 輸入工具的端點決定整句用字。
//!
//! 啟用後，使用者正在輸入的讀音與組字區內的前文會傳送給 Google。
//! 端點沒有公開文件，隨時可能失效；失效時由核心改用本機結果。

pub use self::fetcher::{FetchError, Fetcher, GoogleClientConfig};
pub use self::protocol::{ENDPOINT, INPUT_METHOD};

mod fetcher;
mod protocol;
#[cfg(test)]
mod test_server;
