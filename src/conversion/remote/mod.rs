//! 以遠端服務決定整句用字的轉換引擎。
//!
//! 這個模組不含任何網路程式。實際的傳輸由外部實作 [`RemoteConverter`] 後注入。
//!
//! 轉換時只讀取已經收到的結果，從不等待遠端：還沒有結果的部分先用本機引擎的
//! 結果，收到後由前端決定何時套用。

use std::fmt::Debug;

pub use self::pinyin::to_pinyin;
pub(crate) use self::{
    engine::GoogleEngine,
    merge::{chars_of, merge},
    store::RemoteStore,
};

mod engine;
mod merge;
mod pinyin;
mod segment;
mod store;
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

impl RemoteRequest {
    /// 遠端是否有足夠的資訊可以回答。
    ///
    /// 只有一個音節又沒有前文時，遠端只能回傳最常用的字，不如使用本機結果。
    pub(crate) fn is_answerable(&self) -> bool {
        self.pinyin.len() > 1 || !self.context.is_empty()
    }
}

/// 遠端對一個請求的回應。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteReply {
    /// 對應的請求。
    pub request: RemoteRequest,
    /// 轉換後的文字。
    ///
    /// 空字串代表查無可用的結果，不需要再查詢。查詢失敗或被放棄時為 `None`，之後可以重送。
    pub text: Option<String>,
}

/// 與遠端收發請求的傳輸層。
///
/// 兩個方法都會在處理按鍵時呼叫，不可以等待網路。
pub trait RemoteConverter: Debug {
    /// 排入請求。每個請求都必須得到剛好一個回應，放棄的請求以 `None` 回應。
    fn request(&self, req: RemoteRequest);
    /// 告知目前仍然需要的請求，在送出新的請求之前呼叫。
    ///
    /// 還在排隊、但不在 `wanted` 中的請求已經過時，應該放棄並以 `None` 回應，
    /// 讓最新的內容不必等待。不支援放棄時可以不處理。
    fn retain(&self, wanted: &[RemoteRequest]) {
        let _ = wanted;
    }
    /// 取出一筆已經完成的回應。
    fn try_recv(&self) -> Option<RemoteReply>;
}
