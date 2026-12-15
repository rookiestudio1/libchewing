//! 遠端結果的快取、查詢中的請求與尚未套用的回應。

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
};

use bstr::ByteSlice;

use super::{
    RemoteConverter, RemoteRequest,
    merge::chars_of,
    segment::{chunks, request_for},
};
use crate::conversion::{Composition, Outcome};

/// 快取的筆數上限。
const CACHE_SIZE: usize = 256;

/// 引擎與編輯器共用的遠端狀態。
///
/// 收到的回應先放在收件匣，呼叫 [`absorb`](Self::absorb) 之後才會影響轉換結果，
/// 讓前端可以決定畫面何時改變。
#[derive(Debug)]
pub(crate) struct RemoteStore {
    inner: RefCell<Inner>,
    /// 轉換結果可能改變時遞增。
    generation: Cell<u64>,
}

#[derive(Debug)]
struct Inner {
    converter: Option<Box<dyn RemoteConverter>>,
    cache: HashMap<RemoteRequest, Entry>,
    in_flight: HashSet<RemoteRequest>,
    inbox: Vec<(RemoteRequest, String)>,
    clock: u64,
    suspended: bool,
    prefer_user: bool,
}

#[derive(Debug)]
struct Entry {
    /// 空字串代表字數不符、不採用的結果，保留下來以免重複查詢。
    text: String,
    updated: u64,
    /// 編輯後暫時沿用的字，仍需要查詢。
    provisional: bool,
}

impl Inner {
    fn insert(&mut self, req: RemoteRequest, text: String, provisional: bool) {
        let text = if text.as_bytes().graphemes().count() == req.pinyin.len() {
            text
        } else {
            String::new()
        };
        self.clock += 1;
        let updated = self.clock;
        self.cache.insert(
            req,
            Entry {
                text,
                updated,
                provisional,
            },
        );
        if self.cache.len() > CACHE_SIZE {
            let oldest = self
                .cache
                .iter()
                .min_by_key(|(_, entry)| entry.updated)
                .map(|(req, _)| req.clone());
            if let Some(oldest) = oldest {
                self.cache.remove(&oldest);
            }
        }
    }
}

impl RemoteStore {
    pub(crate) fn new() -> RemoteStore {
        RemoteStore {
            inner: RefCell::new(Inner {
                converter: None,
                cache: HashMap::new(),
                in_flight: HashSet::new(),
                inbox: vec![],
                clock: 0,
                suspended: false,
                prefer_user: true,
            }),
            generation: Cell::new(0),
        }
    }

    /// 更換傳輸層。先前送出的請求不會再有回應，之後可以重新送出。
    pub(crate) fn set_converter(&self, converter: Option<Box<dyn RemoteConverter>>) {
        let mut inner = self.inner.borrow_mut();
        inner.converter = converter;
        inner.in_flight.clear();
    }

    /// `suspended` 為真時忘記所有結果，也不再送出請求。
    pub(crate) fn set_flags(&self, suspended: bool, prefer_user: bool) {
        let mut inner = self.inner.borrow_mut();
        if (inner.suspended, inner.prefer_user) == (suspended, prefer_user) {
            return;
        }
        inner.suspended = suspended;
        inner.prefer_user = prefer_user;
        if suspended {
            inner.cache.clear();
            inner.in_flight.clear();
            inner.inbox.clear();
        }
        self.invalidate();
    }

    pub(crate) fn prefer_user(&self) -> bool {
        self.inner.borrow().prefer_user
    }

    /// 找出最適合的結果，可能只涵蓋前幾個音節。
    ///
    /// 左邊的用字更新會改變前文。此時沿用前文不同的結果，避免右邊的字先跳回
    /// 本機結果，等新的回應到了再變一次。
    pub(crate) fn lookup(&self, req: &RemoteRequest) -> Option<String> {
        let inner = self.inner.borrow();
        if let Some(entry) = inner.cache.get(req) {
            return (!entry.text.is_empty()).then(|| entry.text.clone());
        }
        if !req.is_answerable() {
            return None;
        }
        inner
            .cache
            .iter()
            .filter(|(key, entry)| !entry.text.is_empty() && req.pinyin.starts_with(&key.pinyin))
            .max_by_key(|(key, entry)| {
                (key.pinyin.len(), key.context == req.context, entry.updated)
            })
            .map(|(_, entry)| entry.text.clone())
    }

    /// 送出請求。已有結果或正在查詢時不重送。
    pub(crate) fn request(&self, req: RemoteRequest) {
        let mut inner = self.inner.borrow_mut();
        if inner.suspended
            || !req.is_answerable()
            || inner.converter.is_none()
            || inner
                .cache
                .get(&req)
                .is_some_and(|entry| !entry.provisional)
            || inner.inbox.iter().any(|(waiting, _)| *waiting == req)
            || !inner.in_flight.insert(req.clone())
        {
            return;
        }
        if let Some(converter) = &inner.converter {
            converter.request(req);
        }
    }

    /// 對還沒有結果的各段送出請求。`shown` 為目前顯示的轉換結果。
    pub(crate) fn request_missing(&self, comp: &Composition, shown: &Outcome) {
        // 失敗的回應不會通知前端，先收下才知道哪些可以重送
        self.pump();
        let Some(chars) = chars_of(shown, comp) else {
            return;
        };
        for range in chunks(comp) {
            if let Some(req) = request_for(comp, &chars, &range) {
                self.request(req);
            }
        }
    }

    /// 直接寫入結果，用來保留已經顯示的字。
    pub(crate) fn seed(&self, req: RemoteRequest, text: String) {
        let mut inner = self.inner.borrow_mut();
        if inner.suspended {
            return;
        }
        inner.insert(req, text, false);
        self.invalidate();
    }

    /// 暫時沿用目前顯示的字，直到收到遠端的結果。已有結果時不改變。
    pub(crate) fn hold(&self, req: RemoteRequest, text: String) {
        let mut inner = self.inner.borrow_mut();
        if inner.suspended || inner.cache.contains_key(&req) {
            return;
        }
        inner.insert(req, text, true);
        self.invalidate();
    }

    /// 顯示的內容是否用到遠端結果。
    pub(crate) fn is_used_by(&self, comp: &Composition, chars: &[String]) -> bool {
        chunks(comp)
            .iter()
            .filter_map(|range| request_for(comp, chars, range))
            .any(|req| self.lookup(&req).is_some())
    }

    /// 各段是否都已經收到結果，不需要再查詢。
    pub(crate) fn is_settled(&self, comp: &Composition, chars: &[String]) -> bool {
        let inner = self.inner.borrow();
        chunks(comp)
            .iter()
            .filter_map(|range| request_for(comp, chars, range))
            .filter(RemoteRequest::is_answerable)
            .all(|req| {
                inner
                    .cache
                    .get(&req)
                    .is_some_and(|entry| !entry.provisional)
            })
    }

    /// 讓各段維持 `chars` 中的字。
    ///
    /// `settled` 為真時視為已確定的結果，不再查詢；否則只是暫用。
    pub(crate) fn keep_shown(&self, comp: &Composition, chars: &[String], settled: bool) {
        for range in chunks(comp) {
            let Some(req) = request_for(comp, chars, &range) else {
                continue;
            };
            let text = chars[range].concat();
            if settled {
                self.seed(req, text);
            } else {
                self.hold(req, text);
            }
        }
    }

    /// 收取回應，有尚未套用的文字時回傳真。不影響轉換結果。
    pub(crate) fn pump(&self) -> bool {
        let mut inner = self.inner.borrow_mut();
        while let Some(reply) = inner.converter.as_ref().and_then(|conv| conv.try_recv()) {
            inner.in_flight.remove(&reply.request);
            if let Some(text) = reply.text
                && !inner.suspended
            {
                inner.inbox.push((reply.request, text));
            }
        }
        !inner.inbox.is_empty()
    }

    /// 套用收到的回應，有套用時回傳真。
    pub(crate) fn absorb(&self) -> bool {
        self.pump();
        let mut inner = self.inner.borrow_mut();
        let inbox = std::mem::take(&mut inner.inbox);
        if inbox.is_empty() {
            return false;
        }
        for (req, text) in inbox {
            inner.insert(req, text, false);
        }
        self.invalidate();
        true
    }

    /// 一句結束，忘記只為了維持畫面而保留、不會再查詢的字。
    pub(crate) fn finish_sentence(&self) {
        let mut inner = self.inner.borrow_mut();
        let before = inner.cache.len();
        inner.cache.retain(|req, _| req.is_answerable());
        if inner.cache.len() != before {
            self.invalidate();
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// 詞庫或設定改變，先前的轉換結果不可再沿用。
    pub(crate) fn invalidate(&self) {
        self.generation.set(self.generation.get() + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::{CACHE_SIZE, RemoteStore};
    use crate::conversion::remote::testing::{FakeConverter, request};

    fn connected() -> (RemoteStore, FakeConverter) {
        let (store, fake) = (RemoteStore::new(), FakeConverter::default());
        store.set_converter(fake.boxed());
        (store, fake)
    }

    #[test]
    fn exact_then_other_context_then_longest_prefix() {
        let store = RemoteStore::new();
        store.seed(request("jin tian", ""), "今天".into());
        store.seed(request("jin tian tian", "好"), "今天天".into());
        store.seed(request("jin tian tian", "我"), "金天天".into());
        let find = |pinyin, context| store.lookup(&request(pinyin, context));
        assert_eq!(Some("今天天".into()), find("jin tian tian", "好"));
        assert_eq!(
            Some("金天天".into()),
            find("jin tian tian", "他"),
            "最近更新者"
        );
        assert_eq!(Some("今天天".into()), find("jin tian tian qi", "好"));
        assert_eq!(None, find("jin", ""), "不可用較長的結果");
        assert_eq!(None, find("ming tian", ""));
    }

    #[test]
    fn reply_is_visible_only_after_absorb() {
        let (store, fake) = connected();
        let req = request("jin tian", "");
        store.request(req.clone());
        assert!(!store.pump());
        fake.reply(req.clone(), Some("今天"));
        assert!(store.pump());
        assert_eq!(None, store.lookup(&req));
        let before = store.generation();
        assert!(store.absorb());
        assert_eq!(Some("今天".into()), store.lookup(&req));
        assert_ne!(before, store.generation());
        assert!(!store.pump());
        assert!(!store.absorb());
    }

    #[test]
    fn duplicate_request_is_sent_once() {
        let (store, fake) = connected();
        let req = request("jin tian", "");
        store.request(req.clone());
        store.request(req.clone());
        assert_eq!(1, fake.take_sent().len());
        fake.reply(req.clone(), Some("今天"));
        store.pump();
        store.request(req.clone());
        assert!(fake.take_sent().is_empty(), "已在收件匣");
        store.absorb();
        store.request(req);
        assert!(fake.take_sent().is_empty(), "已在快取");
    }

    #[test]
    fn prefix_hit_still_requests_the_exact_one() {
        let (store, fake) = connected();
        store.seed(request("jin tian", ""), "今天".into());
        store.request(request("jin tian tian", ""));
        assert_eq!(1, fake.take_sent().len());
    }

    #[test]
    fn held_text_is_used_until_the_reply_arrives() {
        let (store, fake) = connected();
        let req = request("jin tian", "");
        store.hold(req.clone(), "金天".into());
        assert_eq!(Some("金天".into()), store.lookup(&req));
        store.request(req.clone());
        assert_eq!(vec![req.clone()], fake.take_sent());
        fake.reply(req.clone(), Some("今天"));
        store.absorb();
        store.hold(req.clone(), "金天".into());
        assert_eq!(Some("今天".into()), store.lookup(&req));
    }

    #[test]
    fn rejected_length_is_not_requested_again() {
        let (store, fake) = connected();
        let req = request("ye ti", "");
        store.seed(request("ye", ""), "也".into());
        store.request(req.clone());
        fake.take_sent();
        fake.reply(req.clone(), Some("yeti"));
        store.pump();
        store.absorb();
        assert_eq!(None, store.lookup(&req), "不可退而使用前綴");
        store.request(req);
        assert!(fake.take_sent().is_empty());
    }

    #[test]
    fn unanswerable_request_uses_only_its_own_text() {
        let (store, fake) = connected();
        let lone = request("shi", "");
        store.seed(request("shi", "考"), "試".into());
        store.request(lone.clone());
        assert!(fake.take_sent().is_empty());
        assert_eq!(None, store.lookup(&lone), "不可借用其他句子的結果");
        store.seed(lone.clone(), "市".into());
        assert_eq!(Some("市".into()), store.lookup(&lone));
        store.finish_sentence();
        assert_eq!(None, store.lookup(&lone), "不可影響下一句");
        assert!(store.lookup(&request("shi", "考")).is_some());
    }

    #[test]
    fn none_reply_allows_retry_and_is_not_pending() {
        let (store, fake) = connected();
        let req = request("jin tian", "");
        store.request(req.clone());
        fake.take_sent();
        fake.reply(req.clone(), None);
        assert!(!store.pump());
        store.request(req.clone());
        assert_eq!(vec![req], fake.take_sent());
    }

    #[test]
    fn out_of_order_replies_land_on_their_own_request() {
        let (store, fake) = connected();
        let (first, second) = (request("jin tian", ""), request("ming tian", ""));
        store.request(first.clone());
        store.request(second.clone());
        fake.reply(second.clone(), Some("明天"));
        fake.reply(first.clone(), Some("今天"));
        store.pump();
        store.absorb();
        assert_eq!(Some("今天".into()), store.lookup(&first));
        assert_eq!(Some("明天".into()), store.lookup(&second));
    }

    #[test]
    fn suspended_store_forgets_and_sends_nothing() {
        let (store, fake) = connected();
        let (cached, waiting) = (request("jin tian", ""), request("ming tian", ""));
        store.seed(cached.clone(), "今天".into());
        store.request(waiting.clone());
        fake.take_sent();
        store.set_flags(true, true);
        assert_eq!(None, store.lookup(&cached));
        store.seed(cached.clone(), "今天".into());
        store.request(cached.clone());
        fake.reply(waiting.clone(), Some("明天"));
        assert!(!store.pump());
        assert!(fake.take_sent().is_empty());

        store.set_flags(false, true);
        assert_eq!(None, store.lookup(&cached), "恢復後也不可留有先前的內容");
        assert_eq!(None, store.lookup(&waiting));
    }

    #[test]
    fn evicts_oldest_entry_when_full() {
        let store = RemoteStore::new();
        let nth = |i: usize| request(&format!("shi {}", "a".repeat(i + 1)), "");
        for i in 0..CACHE_SIZE {
            store.seed(nth(i), "是啊".into());
        }
        // 重新寫入的項目視為最新
        store.seed(nth(0), "是啊".into());
        store.seed(nth(CACHE_SIZE), "是啊".into());
        assert!(store.lookup(&nth(0)).is_some());
        assert!(store.lookup(&nth(1)).is_none());
        assert!(store.lookup(&nth(2)).is_some());
        assert!(store.lookup(&nth(CACHE_SIZE)).is_some());
    }

    #[test]
    fn replacing_converter_allows_resending() {
        let (store, _old) = connected();
        let req = request("jin tian", "");
        store.request(req.clone());
        let new = FakeConverter::default();
        store.set_converter(new.boxed());
        store.request(req.clone());
        assert_eq!(vec![req], new.take_sent());
    }
}
