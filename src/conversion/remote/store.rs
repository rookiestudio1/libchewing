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
    /// 遠端的結果，可以跨句子使用。空字串代表查無可用的結果。
    cache: HashMap<RemoteRequest, Entry>,
    /// 為了維持畫面而保留的字，優先於 `cache`，只在目前這一句有效。
    kept: HashMap<RemoteRequest, Kept>,
    in_flight: HashSet<RemoteRequest>,
    inbox: Vec<(RemoteRequest, String)>,
    clock: u64,
    suspended: bool,
    prefer_user: bool,
}

#[derive(Debug)]
struct Entry {
    text: String,
    updated: u64,
}

#[derive(Debug)]
struct Kept {
    text: String,
    updated: u64,
    /// 是否不需要再查詢。為假時只是暫用，收到遠端的結果後就捨棄。
    settled: bool,
}

impl Inner {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn insert(&mut self, req: RemoteRequest, text: String) {
        let updated = self.tick();
        self.cache.insert(req, Entry { text, updated });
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

    /// 是否已經有結果，不需要查詢。
    fn is_resolved(&self, req: &RemoteRequest) -> bool {
        self.cache.contains_key(req) || self.kept.get(req).is_some_and(|kept| kept.settled)
    }

    fn give_up_queued(&self) {
        if let Some(converter) = &self.converter {
            converter.retain(&[]);
        }
    }
}

impl RemoteStore {
    pub(crate) fn new() -> RemoteStore {
        RemoteStore {
            inner: RefCell::new(Inner {
                converter: None,
                cache: HashMap::new(),
                kept: HashMap::new(),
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
            inner.give_up_queued();
            inner.cache.clear();
            inner.kept.clear();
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
        if let Some(kept) = inner.kept.get(req) {
            return Some(kept.text.clone());
        }
        if let Some(entry) = inner.cache.get(req)
            && !entry.text.is_empty()
        {
            return Some(entry.text.clone());
        }
        if !req.is_answerable() {
            return None;
        }
        let kept = inner
            .kept
            .iter()
            .map(|(key, kept)| (key, &kept.text, true, kept.updated));
        let cached = inner
            .cache
            .iter()
            .map(|(key, entry)| (key, &entry.text, false, entry.updated));
        kept.chain(cached)
            .filter(|(key, text, ..)| !text.is_empty() && req.pinyin.starts_with(&key.pinyin))
            .max_by_key(|(key, _, is_kept, updated)| {
                (
                    key.pinyin.len(),
                    *is_kept,
                    key.context == req.context,
                    *updated,
                )
            })
            .map(|(_, text, ..)| text.clone())
    }

    /// 送出請求。已有結果或正在查詢時不重送。
    fn request(&self, req: RemoteRequest) {
        let mut inner = self.inner.borrow_mut();
        if inner.suspended
            || !req.is_answerable()
            || inner.converter.is_none()
            || inner.is_resolved(&req)
            || inner.inbox.iter().any(|(waiting, _)| *waiting == req)
            || !inner.in_flight.insert(req.clone())
        {
            return;
        }
        if let Some(converter) = &inner.converter {
            converter.request(req);
        }
    }

    /// 對還沒有結果的各段送出請求，並放棄不再需要的請求。
    ///
    /// `shown` 為目前顯示的轉換結果。
    pub(crate) fn request_missing(&self, comp: &Composition, shown: &Outcome) {
        let Some(chars) = chars_of(shown, comp) else {
            return;
        };
        let wanted: Vec<_> = {
            let inner = self.inner.borrow();
            let wanted = chunks(comp)
                .iter()
                .filter_map(|range| request_for(comp, &chars, range))
                .filter(|req| req.is_answerable() && !inner.is_resolved(req))
                .collect::<Vec<_>>();
            if let Some(converter) = &inner.converter {
                converter.retain(&wanted);
            }
            wanted
        };
        // 失敗或放棄的回應不會通知前端，先收下才知道哪些可以重送
        self.pump();
        for req in wanted {
            self.request(req);
        }
    }

    /// 目前顯示的每個字是否來自遠端結果，或先前保留的字。
    pub(crate) fn coverage(&self, comp: &Composition, chars: &[String]) -> Vec<bool> {
        let mut covered = vec![false; chars.len()];
        for range in chunks(comp) {
            let Some(text) = request_for(comp, chars, &range).and_then(|req| self.lookup(&req))
            else {
                continue;
            };
            for (i, ch) in range.zip(text.as_bytes().graphemes()) {
                covered[i] = chars[i] == ch;
            }
        }
        covered
    }

    /// 選字或送出前段之後，讓剩下的各段維持 `chars` 中的字。
    ///
    /// 整段都來自遠端時不再查詢；含有本機結果時只是暫用，仍要查詢。
    pub(crate) fn keep_shown(&self, comp: &Composition, chars: &[String], covered: &[bool]) {
        for range in chunks(comp) {
            if let Some(req) = request_for(comp, chars, &range) {
                let settled = covered[range.clone()].iter().all(|covered| *covered);
                self.keep(req, chars[range].concat(), settled);
            }
        }
    }

    /// 編輯之後暫用 `chars` 中的字，直到收到遠端的結果。已有結果的段不改變。
    pub(crate) fn hold_shown(&self, comp: &Composition, chars: &[String]) {
        for range in chunks(comp) {
            let Some(req) = request_for(comp, chars, &range) else {
                continue;
            };
            let inner = self.inner.borrow();
            let known = inner.kept.contains_key(&req)
                || inner
                    .cache
                    .get(&req)
                    .is_some_and(|entry| !entry.text.is_empty());
            drop(inner);
            if !known {
                self.keep(req, chars[range].concat(), false);
            }
        }
    }

    fn keep(&self, req: RemoteRequest, text: String, settled: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.suspended {
            return;
        }
        let updated = inner.tick();
        inner.kept.insert(
            req,
            Kept {
                text,
                updated,
                settled,
            },
        );
        self.invalidate();
    }

    /// 收取回應，有尚未套用的文字時回傳真。不影響轉換結果。
    pub(crate) fn pump(&self) -> bool {
        let mut inner = self.inner.borrow_mut();
        while let Some(reply) = inner.converter.as_ref().and_then(|conv| conv.try_recv()) {
            inner.in_flight.remove(&reply.request);
            let Some(text) = reply.text.filter(|_| !inner.suspended) else {
                continue;
            };
            if text.as_bytes().graphemes().count() == reply.request.pinyin.len() {
                inner.inbox.push((reply.request, text));
            } else {
                // 沒有可用的文字，只記住不需要再查詢
                inner.insert(reply.request, String::new());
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
            if inner.kept.get(&req).is_some_and(|kept| !kept.settled) {
                inner.kept.remove(&req);
            }
            inner.insert(req, text);
        }
        self.invalidate();
        true
    }

    /// 一句結束，放棄排隊中的請求，並忘記只為了維持畫面而保留的字。
    pub(crate) fn finish_sentence(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.give_up_queued();
        if !inner.kept.is_empty() {
            inner.kept.clear();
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

    /// 直接寫入遠端的結果。
    #[cfg(test)]
    pub(crate) fn seed(&self, req: RemoteRequest, text: String) {
        self.inner.borrow_mut().insert(req, text);
        self.invalidate();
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
    fn provisional_text_is_used_until_the_reply_arrives() {
        let (store, fake) = connected();
        let req = request("jin tian", "");
        store.keep(req.clone(), "金天".into(), false);
        assert_eq!(Some("金天".into()), store.lookup(&req));
        store.request(req.clone());
        assert_eq!(vec![req.clone()], fake.take_sent());
        fake.reply(req.clone(), Some("今天"));
        store.absorb();
        assert_eq!(Some("今天".into()), store.lookup(&req));
    }

    #[test]
    fn settled_text_overrides_results_only_in_this_sentence() {
        let (store, fake) = connected();
        let req = request("jin tian", "");
        store.seed(req.clone(), "今天".into());
        store.keep(req.clone(), "金天".into(), true);
        store.request(req.clone());
        assert!(fake.take_sent().is_empty());
        assert_eq!(Some("金天".into()), store.lookup(&req));
        // 選字之前送出的請求晚到，也不可改變畫面
        fake.reply(req.clone(), Some("今天"));
        store.absorb();
        assert_eq!(Some("金天".into()), store.lookup(&req));
        store.finish_sentence();
        assert_eq!(Some("今天".into()), store.lookup(&req));
    }

    #[test]
    fn unusable_reply_is_remembered_without_changing_text() {
        for useless in ["", "yeti"] {
            let (store, fake) = connected();
            let req = request("ye ti", "");
            store.seed(request("ye", "我"), "也".into());
            let before = store.lookup(&req);
            assert_eq!(Some("也".into()), before);
            store.request(req.clone());
            fake.take_sent();
            fake.reply(req.clone(), Some(useless));
            assert!(!store.pump());
            assert_eq!(before, store.lookup(&req));
            store.request(req);
            assert!(fake.take_sent().is_empty());
        }
    }

    #[test]
    fn unanswerable_request_uses_only_its_own_text() {
        let (store, fake) = connected();
        let lone = request("shi", "");
        store.seed(request("shi", "考"), "試".into());
        store.request(lone.clone());
        assert!(fake.take_sent().is_empty());
        assert_eq!(None, store.lookup(&lone), "不可借用其他句子的結果");
        store.keep(lone.clone(), "市".into(), true);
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
        store.keep(cached.clone(), "今天".into(), true);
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
