//! 遠端轉換相關測試共用的資料。

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use super::{RemoteConverter, RemoteReply, RemoteRequest};
use crate::{
    conversion::{ChewingEngine, Composition, Decoder, LatticeBuilder, RuleFilter, Symbol},
    dictionary::{LookupStrategy, StringTable, StringTableBuilder, WordVariant},
    lm::{StaticDict, StaticDictBuilder, StaticDictEntry, StaticLm},
    zhuyin::Syllable,
};

/// 將以空白分隔的注音轉成音節。
pub(crate) fn syllables(zhuyin: &str) -> Vec<Syllable> {
    zhuyin
        .split_whitespace()
        .map(|s| s.parse().expect("測試資料的注音有誤"))
        .collect()
}

/// 以（詞, 注音）建立測試用的系統詞庫。
pub(crate) fn words(entries: &[(&str, &str)]) -> (StringTable, StaticDict) {
    let mut builder = StringTableBuilder::new();
    for (word, _) in entries {
        builder.insert(word);
    }
    // 詞數極少時完美雜湊可能永遠找不到解，加上用不到的詞避開
    for i in 0..32 {
        builder.insert(&format!("#{i}"));
    }
    let string_table = builder.build();
    let mut dict = StaticDictBuilder::new();
    for (word, zhuyin) in entries {
        dict.insert(
            &syllables(zhuyin),
            StaticDictEntry {
                wid: string_table.get_wid(word).expect("剛加入的詞"),
                variant: WordVariant::Primary,
            },
        );
    }
    (string_table, dict.build())
}

/// 以空白分隔的注音與符號建立組字內容。不是注音的部分視為直接輸入的符號。
pub(crate) fn composition(input: &str) -> Composition {
    let mut comp = Composition::new();
    for part in input.split_whitespace() {
        comp.push(match part.parse::<Syllable>() {
            Ok(syl) => Symbol::from(syl),
            Err(_) => Symbol::Grapheme(part.to_owned()),
        });
    }
    comp
}

/// 與正式的模糊引擎相同設定的本機引擎。
pub(crate) fn fuzzy_engine() -> ChewingEngine {
    let mut rule_filter = RuleFilter::new();
    rule_filter.enable();
    ChewingEngine {
        word_lattice_builder: LatticeBuilder {
            strategy: LookupStrategy::FuzzyPartialPrefix,
        },
        decoder: Decoder {
            lm: StaticLm::new(),
            lambda: Decoder::LAMBDA,
        },
        rule_filter,
    }
}

/// 建立請求。`pinyin` 以空白分隔。
pub(crate) fn request(pinyin: &str, context: &str) -> RemoteRequest {
    RemoteRequest {
        pinyin: pinyin.split_whitespace().map(String::from).collect(),
        context: context.into(),
    }
}

#[derive(Debug, Default)]
struct FakeState {
    sent: Vec<RemoteRequest>,
    wanted: Vec<RemoteRequest>,
    replies: VecDeque<RemoteReply>,
}

/// 記錄請求，由測試決定何時回應的傳輸層。複製後共用同一份狀態。
#[derive(Debug, Default, Clone)]
pub(crate) struct FakeConverter(Rc<RefCell<FakeState>>);

impl FakeConverter {
    pub(crate) fn boxed(&self) -> Option<Box<dyn RemoteConverter>> {
        Some(Box::new(self.clone()))
    }
    /// 取出至今收到的請求。
    pub(crate) fn take_sent(&self) -> Vec<RemoteRequest> {
        std::mem::take(&mut self.0.borrow_mut().sent)
    }
    /// 最近一次得知仍然需要的請求。
    pub(crate) fn wanted(&self) -> Vec<RemoteRequest> {
        self.0.borrow().wanted.clone()
    }
    pub(crate) fn reply(&self, request: RemoteRequest, text: Option<&str>) {
        self.0.borrow_mut().replies.push_back(RemoteReply {
            request,
            text: text.map(String::from),
        });
    }
}

impl RemoteConverter for FakeConverter {
    fn request(&self, req: RemoteRequest) {
        self.0.borrow_mut().sent.push(req);
    }
    fn retain(&self, wanted: &[RemoteRequest]) {
        self.0.borrow_mut().wanted = wanted.to_vec();
    }
    fn try_recv(&self) -> Option<RemoteReply> {
        self.0.borrow_mut().replies.pop_front()
    }
}
