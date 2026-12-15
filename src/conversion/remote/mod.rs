//! 以遠端服務決定整句用字的轉換引擎。
//!
//! 這個模組不含任何網路程式。實際的傳輸由外部實作後注入。

pub use self::pinyin::to_pinyin;
pub(crate) use self::merge::merge;

mod merge;
mod pinyin;
mod segment;
#[cfg(test)]
pub(crate) mod testing;

/// 一段要請遠端轉換的音節。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RemoteRequest {
    /// 每個音節的漢語拼音，不含聲調。
    pub pinyin: Vec<String>,
    /// 這一段左邊已經顯示的中文字，沒有則為空字串。
    pub context: String,
}
