//! 以遠端服務決定整句用字的轉換引擎。
//!
//! 這個模組不含任何網路程式。實際的傳輸由外部實作後注入。

pub use self::pinyin::to_pinyin;

mod pinyin;
#[cfg(test)]
pub(crate) mod testing;
