//! 預測下個字：依已經送出的文字，列出接下來可能的字詞。

use std::collections::HashMap;

use crate::{
    dictionary::{StringTable, WordId},
    lm::StaticLm,
};

/// 最多往前看幾個字。語言模型只有相鄰兩個詞的關係，看更多字幾乎沒有幫助。
const LOOK_BACK: usize = 3;

/// 到處都能接的字，排在其他結果之後。
const PARTICLES: &str = "的了是在和與及也就都而但或於之吧嗎呢啊嘛呀";

/// 語言模型只有漢字，句尾的標點以規則決定：（結尾, 依序列出的標點）。
const PUNCTUATION: &[(&[&str], &[&str])] = &[
    (
        &["嗎", "呢", "為什麼", "怎麼辦", "什麼", "誰", "哪裡", "多少"],
        &["？"],
    ),
    (&["吧"], &["。", "？"]),
    (&["啊", "呀", "啦", "喔", "耶"], &["！"]),
];

/// `context` 的結尾像是一句話結束時，接下來可能的標點。
fn punctuation(context: &str) -> &'static [&'static str] {
    PUNCTUATION
        .iter()
        .find(|(endings, _)| endings.iter().any(|ending| context.ends_with(ending)))
        .map_or(&[], |(_, marks)| marks)
}

fn is_han(ch: char) -> bool {
    matches!(ch, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

fn is_particle(text: &str) -> bool {
    let mut chars = text.chars();
    matches!((chars.next(), chars.next()), (Some(ch), None) if PARTICLES.contains(ch))
}

/// 語言模型沒有收錄時回傳 `None`，而不是下限值。
fn word_probability(lm: &StaticLm, wid: WordId) -> Option<f64> {
    let log10 = lm.unigram(wid);
    (log10 > StaticLm::UNIGRAM_FLOOR).then(|| 10f64.powf(log10))
}

/// 內建詞表中兩個字以上的詞，依文字排序，用來找出相同開頭的詞。
#[derive(Debug)]
pub(super) struct PrefixIndex(Box<[(WordId, f64)]>);

impl PrefixIndex {
    pub(super) fn new(words: &StringTable, lm: &StaticLm) -> PrefixIndex {
        let mut index: Vec<(&str, WordId, f64)> = (WordId::MIN_STATIC..WordId::MIN_RUNTIME)
            .map_while(|id| Some((words.get_text(WordId(id))?, WordId(id))))
            .filter(|(text, _)| text.chars().nth(1).is_some() && text.chars().all(is_han))
            .filter_map(|(text, wid)| Some((text, wid, word_probability(lm, wid)?)))
            .collect();
        index.sort_unstable_by_key(|(text, ..)| *text);
        PrefixIndex(index.into_iter().map(|(_, wid, p)| (wid, p)).collect())
    }

    /// 以 `prefix` 開頭的詞、去掉開頭後剩下的文字與機率，不含 `prefix` 本身。
    fn completions<'a>(
        &'a self,
        words: &'a StringTable,
        prefix: &str,
    ) -> impl Iterator<Item = (&'a str, f64)> {
        let text = |wid: WordId| words.get_text(wid).unwrap_or_default();
        let start = self.0.partition_point(|(wid, _)| text(*wid) < prefix);
        self.0[start..]
            .iter()
            .map_while(move |(wid, p)| Some((text(*wid).strip_prefix(prefix)?, *p)))
            .filter(|(rest, _)| !rest.is_empty())
    }
}

/// 查詢預測需要的資料。
pub(super) struct Source<'a> {
    pub(super) words: &'a StringTable,
    pub(super) lm: &'a StaticLm,
    pub(super) index: &'a PrefixIndex,
}

#[derive(Default)]
struct Score {
    probability: f64,
    /// 語言模型的詞對機率只有少數幾級，同分時比較常用的詞在前。
    common: f64,
}

type Scores<'a> = HashMap<&'a str, Score>;

impl<'a> Source<'a> {
    /// 接在 `context` 之後的標點與字詞，標點在前，最多 `limit` 個。
    pub(super) fn predict(&self, context: &str, limit: usize) -> Vec<String> {
        let mut starts: Vec<usize> = context
            .char_indices()
            .rev()
            .take_while(|(_, ch)| is_han(*ch))
            .take(LOOK_BACK)
            .map(|(at, _)| at)
            .collect();
        starts.reverse();

        let mut found: Vec<&str> = vec![];
        let mut particles: Vec<&str> = vec![];
        // 字數多的比較準，先列完再用比較少的字補
        for start in starts {
            for text in self.level(&context[start..]) {
                if found.len() >= limit {
                    break;
                }
                let list = if is_particle(text) {
                    &mut particles
                } else {
                    &mut found
                };
                if !list.contains(&text) {
                    list.push(text);
                }
            }
        }
        let marks = punctuation(context).iter().copied();
        let all = marks.chain(found).chain(particles);
        all.take(limit).map(str::to_owned).collect()
    }

    /// 以整個 `suffix` 為開頭時，後面可能的文字，由高到低。
    fn level(&self, suffix: &str) -> Vec<&'a str> {
        let mut scores = Scores::new();
        for (rest, p) in self.index.completions(self.words, suffix) {
            add(&mut scores, rest, p, p);
        }
        // `best[i]` 是前 i 個字切成詞時，最後一個詞是哪個、機率多少
        let ends: Vec<usize> = suffix
            .char_indices()
            .map(|(at, ch)| at + ch.len_utf8())
            .collect();
        let mut best: Vec<Vec<(WordId, f64)>> = Vec::with_capacity(ends.len());
        for (i, &end) in ends.iter().enumerate() {
            let mut last_words = vec![];
            let whole = self.words.get_wid(&suffix[..end]);
            if let Some((wid, p)) =
                whole.and_then(|wid| Some((wid, word_probability(self.lm, wid)?)))
            {
                last_words.push((wid, p));
            }
            for j in 0..i {
                let Some(wid) = self.words.get_wid(&suffix[ends[j]..end]) else {
                    continue;
                };
                let p: f64 = best[j]
                    .iter()
                    .map(|(prev, p)| p * 10f64.powf(self.lm.bigram(*prev, wid)))
                    .sum();
                if p > 0.0 {
                    last_words.push((wid, p));
                }
            }
            best.push(last_words);
        }
        for (last_words, &end) in best.iter().zip(&ends) {
            let typed = &suffix[end..];
            for (last, p) in last_words {
                for (next, log10) in self.lm.following(*last) {
                    let Some(rest) = self
                        .words
                        .get_text(next)
                        .and_then(|text| text.strip_prefix(typed))
                        .filter(|rest| !rest.is_empty() && rest.chars().all(is_han))
                    else {
                        continue;
                    };
                    let common = word_probability(self.lm, next).unwrap_or_default();
                    add(&mut scores, rest, p * 10f64.powf(log10), common);
                }
            }
        }
        let mut scores: Vec<_> = scores.into_iter().collect();
        scores.sort_unstable_by(|(a_text, a), (b_text, b)| {
            b.probability
                .total_cmp(&a.probability)
                .then(b.common.total_cmp(&a.common))
                .then(a_text.cmp(b_text))
        });
        scores.into_iter().map(|(text, _)| text).collect()
    }
}

fn add<'a>(scores: &mut Scores<'a>, text: &'a str, probability: f64, common: f64) {
    let score = scores.entry(text).or_default();
    score.probability += probability;
    score.common = score.common.max(common);
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use crate::{
        dictionary::StringTableBuilder,
        editor::{Editor, EditorBuilder},
        lm::{LoadMode, StaticLm, StaticLmCompiler},
    };

    fn editor() -> Editor {
        let unigrams = [
            ("吃", -3.0),
            ("晚", -4.0),
            ("晚上", -3.5),
            ("晚餐", -4.2),
            ("晚飯", -5.0),
            ("位元", -5.0),
            ("組", -3.5),
            ("的", -1.5),
            ("版本", -4.0),
            ("了", -2.0),
            ("什麼", -3.0),
            ("人", -3.0),
        ];
        let bigrams = [
            ("吃", "晚餐", -2.1),
            ("吃", "晚飯", -2.8),
            ("位元", "的", -0.8),
            ("位元", "組", -1.1),
            ("位元", "版本", -1.6),
            ("晚", "了", -0.9),
            ("什麼", "人", -1.5),
            ("什麼", "的", -1.0),
        ];
        let mut words = StringTableBuilder::new();
        for (word, _) in unigrams {
            words.insert(word);
        }
        // 詞數極少時完美雜湊可能永遠找不到解，加上用不到的詞避開
        for i in 0..32 {
            words.insert(&format!("#{i}"));
        }
        let words = words.build();
        let wid = |word| words.get_wid(word).unwrap();
        let mut lm = StaticLmCompiler::new();
        lm.reserve_unigrams(words.len());
        for (word, p) in unigrams {
            lm.insert_unigram(wid(word), p);
        }
        for (a, b, p) in bigrams {
            lm.insert_bigram(wid(a), wid(b), p);
        }
        let mut buf = vec![];
        lm.to_writer(&mut buf).unwrap();
        EditorBuilder::new()
            .static_lm(StaticLm::from_reader(buf.as_slice(), LoadMode::Lazy).unwrap())
            .string_table(words)
            .build()
    }

    #[test]
    fn longer_context_first() {
        assert_eq!(
            ["餐", "飯", "上", "了"],
            *editor().predict_next("要去吃晚", 5)
        );
    }

    #[test]
    fn particles_go_last() {
        assert_eq!(["組", "版本", "的"], *editor().predict_next("位元", 5));
    }

    #[test]
    fn limit_is_respected() {
        assert_eq!(["組"], *editor().predict_next("位元", 1));
    }

    #[test]
    fn only_last_three_matter() {
        let ed = editor();
        assert!(!ed.predict_next("吃晚", 5).is_empty());
        assert_eq!(ed.predict_next("吃晚", 5), ed.predict_next("你好吃晚", 5));
    }

    #[test]
    fn context_after_punctuation() {
        let ed = editor();
        assert_eq!(ed.predict_next("吃晚", 5), ed.predict_next("位元，吃晚", 5));
        assert_eq!(ed.predict_next("晚", 5), ed.predict_next("吃，晚", 5));
    }

    #[test]
    fn punctuation_after_sentence_ending() {
        let ed = editor();
        for context in [
            "是嗎",
            "你呢",
            "為什麼",
            "怎麼辦",
            "什麼",
            "是誰",
            "在哪裡",
            "多少",
        ] {
            assert_eq!(["？"], *ed.predict_next(context, 1), "{context}");
        }
        assert_eq!(["。", "？"], *ed.predict_next("走吧", 5));
        for context in ["好啊", "對呀", "好啦", "好喔", "好耶"] {
            assert_eq!(["！"], *ed.predict_next(context, 5), "{context}");
        }
        assert_eq!(["。"], *ed.predict_next("走吧", 1));
        assert!(ed.predict_next("走吧", 0).is_empty());
        assert!(ed.predict_next("是嗎？", 5).is_empty());
    }

    #[test]
    fn punctuation_goes_before_words() {
        assert_eq!(["？", "人", "的"], *editor().predict_next("什麼", 5));
        assert_eq!(["？", "人"], *editor().predict_next("什麼", 2));
    }

    #[test]
    fn nothing_to_predict() {
        let ed = editor();
        for context in ["", "，", "abc", "龘", "晚，"] {
            assert!(ed.predict_next(context, 5).is_empty(), "{context}");
        }
        assert!(ed.predict_next("位元", 0).is_empty());
        assert!(Editor::fallback().predict_next("吃晚", 5).is_empty());
    }

    /// 以 `CHEWING_PATH` 指定正式詞庫的目錄後執行。
    #[test]
    #[ignore = "需要正式詞庫"]
    fn real_dictionary() {
        let path = std::env::var("CHEWING_PATH").expect("CHEWING_PATH");
        let user = std::env::temp_dir().join("chewing-predict-test");
        let user = user.to_string_lossy().into_owned();
        let ed = Editor::chewing(Some(path), Some(user)).unwrap();
        let begin = Instant::now();
        ed.predict_next("要去吃晚", 5);
        let first = begin.elapsed();
        let contexts = ["要去吃晚", "位元", "生日快", "今天天氣", "我", "的", "一"];
        let begin = Instant::now();
        for i in 0..1000 {
            ed.predict_next(contexts[i % contexts.len()], 5);
        }
        println!("第一次 {first:?}，之後平均 {:?}", begin.elapsed() / 1000);
        for context in contexts {
            println!("{context} {:?}", ed.predict_next(context, 5));
        }
        assert_eq!(["餐", "飯"], ed.predict_next("要去吃晚", 5)[..2]);
        assert_eq!("組", ed.predict_next("位元", 5)[0]);
        assert_eq!("樂", ed.predict_next("生日快", 5)[0]);
        assert_eq!("好", ed.predict_next("今天天氣", 5)[0]);
    }
}
