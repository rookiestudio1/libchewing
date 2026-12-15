//! 驗證遠端結果並與本機結果合併。

use std::ops::Range;

use bstr::ByteSlice;

use super::{
    RemoteRequest,
    segment::{chunks, request_for, runs},
};
use crate::{
    conversion::{Composition, ConvertCtx, Interval, Outcome, Span, chewing::glue_fn},
    dictionary::LookupStrategy,
    zhuyin::{Syllable, SyllableVec},
};

/// 查詢一段音節的遠端結果。
///
/// 回傳的文字可以只涵蓋請求的前幾個音節。
pub(crate) type Lookup<'a> = &'a dyn Fn(&RemoteRequest) -> Option<String>;

/// 以遠端結果取代本機結果中的用字。
///
/// 第 0 筆為合併後的結果，後面是文字不同的本機結果。沒有任何可用的遠端結果時
/// 原樣回傳 `local`。
pub(crate) fn merge(
    local: Vec<Outcome>,
    ctx: ConvertCtx<'_>,
    comp: &Composition,
    prefer_user: bool,
    lookup: Lookup<'_>,
) -> Vec<Outcome> {
    let Some(mut chars) = local.first().and_then(|best| chars_of(best, comp)) else {
        return local;
    };
    let mut replaced = false;
    for range in chunks(comp) {
        // 左邊的段已經合併完成，前文要用合併後的字
        let Some(text) = request_for(comp, &chars, &range).and_then(|req| lookup(&req)) else {
            continue;
        };
        let text: Vec<&str> = text.as_bytes().graphemes().collect();
        if text.is_empty() || text.len() > range.len() {
            continue;
        }
        let syllables = syllables_of(comp, &range);
        if !text
            .iter()
            .zip(&syllables)
            .all(|(ch, syl)| is_word(ctx, &[*syl], ch))
        {
            continue;
        }
        for (slot, ch) in chars[range].iter_mut().zip(&text) {
            *slot = (*ch).to_owned();
        }
        replaced = true;
    }
    if !replaced {
        return local;
    }
    let runs = runs(comp);
    if prefer_user {
        for run in &runs {
            apply_user_phrases(ctx, &syllables_of(comp, run), &mut chars[run.clone()]);
        }
    }
    let merged = Outcome {
        intervals: build_intervals(ctx, comp, &runs, &chars),
        cost: local[0].cost,
    };
    let text_of = |outcome: &Outcome| -> String {
        outcome
            .intervals
            .iter()
            .map(|it| it.text.as_ref())
            .collect()
    };
    let merged_text = text_of(&merged);
    let others = local.into_iter().filter(|o| text_of(o) != merged_text);
    std::iter::once(merged).chain(others).collect()
}

/// 每個符號對應的字。
///
/// 有詞展開成不同字數（短打詞彙、多字元符號）時位置無法一一對應，回傳 `None`。
pub(crate) fn chars_of(outcome: &Outcome, comp: &Composition) -> Option<Vec<String>> {
    let mut chars = Vec::with_capacity(comp.len());
    for interval in &outcome.intervals {
        let before = chars.len();
        chars.extend(interval.text.as_bytes().graphemes().map(String::from));
        if chars.len() - before != interval.src.len() {
            return None;
        }
    }
    (chars.len() == comp.len()).then_some(chars)
}

fn syllables_of(comp: &Composition, range: &Range<usize>) -> Vec<Syllable> {
    comp.symbols()[range.clone()]
        .iter()
        .filter_map(|sym| sym.to_syllable())
        .collect()
}

/// `text` 是否為詞庫中讀音相符的詞。使用者沒有打的聲調不列入比對。
fn is_word(ctx: ConvertCtx<'_>, syllables: &[Syllable], text: &str) -> bool {
    // 先查字串表，絕大多數不成詞的組合不需要查詢詞庫
    ctx.string_table.get_wid(text).is_some_and(|wid| {
        ctx.dict
            .lookup(syllables, LookupStrategy::FuzzyPartialPrefix)
            .iter()
            .any(|entry| entry.wid == wid)
    })
}

/// 以讀音相符的自訂詞取代，從左到右，較長者優先。
fn apply_user_phrases(ctx: ConvertCtx<'_>, syllables: &[Syllable], chars: &mut [String]) {
    let mut start = 0;
    while start < syllables.len() {
        let longest = (syllables.len() - start).min(SyllableVec::MAX_LEN);
        let found = (2..=longest).rev().find_map(|len| {
            ctx.dict
                .user_dict
                .lookup(
                    &syllables[start..start + len],
                    LookupStrategy::FuzzyPartialPrefix,
                )
                .into_iter()
                .filter(|(_, boost)| *boost >= 0)
                .filter_map(|(wid, boost)| {
                    let text = ctx.string_table.get_text(wid)?;
                    let text: Vec<_> = text.as_bytes().graphemes().map(String::from).collect();
                    (text.len() == len).then_some((boost, text))
                })
                .max_by_key(|(boost, _)| *boost)
                .map(|(_, text)| text)
        });
        match found {
            Some(text) => {
                let end = start + text.len();
                chars[start..end].clone_from_slice(&text);
                start = end;
            }
            None => start += 1,
        }
    }
}

fn build_intervals(
    ctx: ConvertCtx<'_>,
    comp: &Composition,
    runs: &[Range<usize>],
    chars: &[String],
) -> Vec<Interval> {
    let mut spans = vec![];
    let mut pos = 0;
    while pos < comp.len() {
        if let Some(run) = runs.iter().find(|run| run.start == pos) {
            spans.extend(split_words(
                ctx,
                &syllables_of(comp, run),
                &chars[run.clone()],
                pos,
            ));
            pos = run.end;
            continue;
        }
        let end = comp
            .selections()
            .iter()
            .find(|sel| sel.start == pos)
            .map_or(pos + 1, |sel| sel.end);
        spans.push(pos..end);
        pos = end;
    }
    spans
        .into_iter()
        .map(|span| Interval {
            src: Span {
                start: span.start,
                end: span.end,
            },
            start: span.start,
            end: span.end,
            text: chars[span].concat().into_boxed_str(),
        })
        .fold(vec![], |acc, interval| glue_fn(comp, acc, interval))
}

/// 切成詞數最少的詞，同詞數時前面的詞較長者優先。
fn split_words(
    ctx: ConvertCtx<'_>,
    syllables: &[Syllable],
    chars: &[String],
    offset: usize,
) -> Vec<Range<usize>> {
    let len = chars.len();
    // best[i] 為從 i 切到結尾的（詞數, 第一個詞的結尾）
    let mut best = vec![(0, len); len + 1];
    for start in (0..len).rev() {
        best[start] = (best[start + 1].0 + 1, start + 1);
        for end in start + 2..=len.min(start + SyllableVec::MAX_LEN) {
            let count = best[end].0 + 1;
            if count <= best[start].0
                && is_word(ctx, &syllables[start..end], &chars[start..end].concat())
            {
                best[start] = (count, end);
            }
        }
    }
    let mut words = vec![];
    let mut pos = 0;
    while pos < len {
        let end = best[pos].1;
        words.push(offset + pos..offset + end);
        pos = end;
    }
    words
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::merge;
    use crate::{
        conversion::{
            Composition, ConvertCtx, Gap, Interval, Outcome, Selection, SelectionKind, Span,
            remote::{
                RemoteRequest,
                testing::{composition, syllables, words},
            },
        },
        dictionary::{CompositeDict, StringTable},
        user::{UserDict, UserHistory},
    };

    struct Fixture {
        st: StringTable,
        dict: CompositeDict,
    }

    impl Fixture {
        /// `user` 為自訂詞（詞, 注音, 偏好）。
        fn new(entries: &[(&str, &str)], user: &[(&str, &str, i8)]) -> Fixture {
            let (mut st, static_dict) = words(entries);
            let mut user_dict = UserDict::new();
            for (word, zhuyin, boost) in user {
                user_dict.insert_with_pref(&syllables(zhuyin), st.intern(word), *boost);
            }
            let dict = CompositeDict::new(static_dict, UserHistory::new(), user_dict);
            Fixture { st, dict }
        }
        fn merge(
            &self,
            comp: &Composition,
            local: &str,
            prefer_user: bool,
            lookup: &dyn Fn(&RemoteRequest) -> Option<String>,
        ) -> Vec<Outcome> {
            let ctx = ConvertCtx {
                dict: &self.dict,
                string_table: &self.st,
            };
            merge(vec![outcome(local)], ctx, comp, prefer_user, lookup)
        }
    }

    /// 每個字各自成詞的本機結果。
    fn outcome(text: &str) -> Outcome {
        let intervals = text
            .chars()
            .enumerate()
            .map(|(i, ch)| Interval {
                src: Span {
                    start: i,
                    end: i + 1,
                },
                start: i,
                end: i + 1,
                text: ch.to_string().into_boxed_str(),
            })
            .collect();
        Outcome {
            intervals,
            cost: 1.0,
        }
    }

    fn texts(outcomes: &[Outcome]) -> Vec<String> {
        outcomes
            .iter()
            .map(|o| o.intervals.iter().map(|i| i.text.as_ref()).collect())
            .collect()
    }

    const TRY: &[(&str, &str)] = &[
        ("在", "ㄗㄞˋ"),
        ("再", "ㄗㄞˋ"),
        ("試", "ㄕˋ"),
        ("看", "ㄎㄢˋ"),
        ("試試看", "ㄕˋ ㄕˋ ㄎㄢˋ"),
    ];
    const BUY: &[(&str, &str)] = &[
        ("買", "ㄇㄞˇ"),
        ("賣", "ㄇㄞˋ"),
        ("菜", "ㄘㄞˋ"),
        ("彩", "ㄘㄞˇ"),
    ];
    const NAME: &[(&str, &str)] = &[
        ("王", "ㄨㄤˊ"),
        ("小", "ㄒㄧㄠˇ"),
        ("曉", "ㄒㄧㄠˇ"),
        ("明", "ㄇㄧㄥˊ"),
        ("小明", "ㄒㄧㄠˇ ㄇㄧㄥˊ"),
    ];
    const WEATHER: &[(&str, &str)] = &[
        ("今", "ㄐㄧㄣ"),
        ("天", "ㄊㄧㄢ"),
        ("氣", "ㄑㄧˋ"),
        ("器", "ㄑㄧˋ"),
        ("今天", "ㄐㄧㄣ ㄊㄧㄢ"),
        ("天天", "ㄊㄧㄢ ㄊㄧㄢ"),
        ("天氣", "ㄊㄧㄢ ㄑㄧˋ"),
    ];

    #[test]
    fn replaces_text_when_valid() {
        let fx = Fixture::new(TRY, &[]);
        let comp = composition("ㄗㄞ ㄕ ㄕ ㄎㄢ");
        let out = fx.merge(&comp, "在試試看", true, &|req| {
            assert_eq!(["zai", "shi", "shi", "kan"], req.pinyin[..]);
            Some("再試試看".into())
        });
        assert_eq!(["再試試看", "在試試看"], texts(&out)[..]);
    }

    #[test]
    fn identical_local_result_is_not_repeated() {
        let fx = Fixture::new(TRY, &[]);
        let comp = composition("ㄗㄞ ㄕ ㄕ ㄎㄢ");
        let out = fx.merge(&comp, "再試試看", true, &|_| Some("再試試看".into()));
        assert_eq!(["再試試看"], texts(&out)[..]);
    }

    #[test]
    fn rejects_longer_text() {
        let fx = Fixture::new(BUY, &[]);
        let out = fx.merge(&composition("ㄇㄞ ㄘㄞ"), "賣菜", true, &|_| {
            Some("買菜菜".into())
        });
        assert_eq!(["賣菜"], texts(&out)[..]);
    }

    #[test]
    fn rejects_tone_mismatch() {
        let fx = Fixture::new(BUY, &[]);
        let out = fx.merge(&composition("ㄇㄞˇ ㄘㄞ"), "買彩", true, &|_| {
            Some("賣菜".into())
        });
        assert_eq!(["買彩"], texts(&out)[..]);
    }

    #[test]
    fn accepts_any_tone_when_toneless() {
        let fx = Fixture::new(BUY, &[]);
        let out = fx.merge(&composition("ㄇㄞ ㄘㄞ"), "買彩", true, &|_| {
            Some("賣菜".into())
        });
        assert_eq!("賣菜", texts(&out)[0]);
    }

    #[test]
    fn rejects_unknown_characters() {
        let fx = Fixture::new(BUY, &[]);
        let out = fx.merge(&composition("ㄇㄞ ㄘㄞ"), "買菜", true, &|_| {
            Some("my".into())
        });
        assert_eq!(["買菜"], texts(&out)[..]);
    }

    #[test]
    fn prefix_covers_only_leading_syllables() {
        let fx = Fixture::new(WEATHER, &[]);
        let comp = composition("ㄐㄧㄣ ㄊㄧㄢ ㄊㄧㄢ ㄑㄧ");
        let out = fx.merge(&comp, "天天天器", true, &|_| Some("今天".into()));
        assert_eq!("今天天器", texts(&out)[0]);
    }

    #[test]
    fn selection_is_never_sent_nor_overwritten() {
        let mut fx = Fixture::new(BUY, &[]);
        let mut comp = composition("ㄇㄞ ㄘㄞ ㄇㄞ ㄘㄞ");
        comp.push_selection(Selection {
            start: 0,
            end: 1,
            wid: fx.st.intern("賣"),
            kind: SelectionKind::Manual,
        });
        let sent = RefCell::new(vec![]);
        let out = fx.merge(&comp, "賣彩買彩", true, &|req| {
            sent.borrow_mut().push(req.clone());
            Some("菜買菜".into())
        });
        assert_eq!("賣菜買菜", texts(&out)[0]);
        let sent = sent.into_inner();
        assert_eq!(1, sent.len());
        assert_eq!(["cai", "mai", "cai"], sent[0].pinyin[..]);
        assert_eq!("賣", sent[0].context);
    }

    #[test]
    fn context_uses_already_merged_text() {
        let fx = Fixture::new(BUY, &[]);
        let mut comp = composition("ㄇㄞ ㄘㄞ ㄇㄞ ㄘㄞ");
        comp.set_gap(2, Gap::Break);
        let out = fx.merge(&comp, "買彩買彩", true, &|req| match req.context.as_str() {
            "" => Some("賣菜".into()),
            "賣菜" => Some("買菜".into()),
            other => panic!("前文應為已合併的字，實際為 {other}"),
        });
        assert_eq!("賣菜買菜", texts(&out)[0]);
    }

    #[test]
    fn user_phrase_wins_only_when_enabled() {
        let fx = Fixture::new(NAME, &[("王曉明", "ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ", 0)]);
        let comp = composition("ㄨㄤ ㄒㄧㄠ ㄇㄧㄥ");
        let remote = |_: &RemoteRequest| Some("王小明".to_owned());
        let on = fx.merge(&comp, "王小明", true, &remote);
        assert_eq!("王曉明", texts(&on)[0]);
        assert_eq!(1, on[0].intervals.len());
        let off = fx.merge(&comp, "王小明", false, &remote);
        assert_eq!("王小明", texts(&off)[0]);
    }

    #[test]
    fn single_character_user_word_does_not_override() {
        let fx = Fixture::new(NAME, &[("曉", "ㄒㄧㄠˇ", 10)]);
        let comp = composition("ㄨㄤ ㄒㄧㄠ ㄇㄧㄥ");
        let out = fx.merge(&comp, "王曉明", true, &|_| Some("王小明".into()));
        assert_eq!("王小明", texts(&out)[0]);
    }

    #[test]
    fn user_phrase_with_unequal_length_is_ignored() {
        // 短打詞彙：兩個音節代表更長的詞
        let fx = Fixture::new(NAME, &[("王小明先生", "ㄨㄤˊ ㄒㄧㄠˇ", 0)]);
        let comp = composition("ㄨㄤ ㄒㄧㄠ ㄇㄧㄥ");
        let out = fx.merge(&comp, "王曉明", true, &|_| Some("王小明".into()));
        assert_eq!("王小明", texts(&out)[0]);
    }

    #[test]
    fn banned_or_negative_user_phrase_is_ignored() {
        for boost in [UserDict::MIN, -10] {
            let fx = Fixture::new(NAME, &[("王曉明", "ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ", boost)]);
            let comp = composition("ㄨㄤ ㄒㄧㄠ ㄇㄧㄥ");
            let out = fx.merge(&comp, "王曉明", true, &|_| Some("王小明".into()));
            assert_eq!("王小明", texts(&out)[0], "{boost}");
        }
    }

    #[test]
    fn merge_keeps_symbols_in_place() {
        let fx = Fixture::new(WEATHER, &[]);
        let comp = composition("ㄐㄧㄣ ㄊㄧㄢ a 1 ， ㄊㄧㄢ ㄑㄧ");
        let out = fx.merge(&comp, "今天a1，天器", true, &|req| {
            Some(
                if req.pinyin[0] == "jin" {
                    "今天"
                } else {
                    "天氣"
                }
                .into(),
            )
        });
        assert_eq!("今天a1，天氣", texts(&out)[0]);
        let mut next = 0;
        for it in &out[0].intervals {
            assert_eq!((next, next), (it.start, it.src.start), "{out:?}");
            assert_eq!(it.len(), it.src.len());
            assert_eq!(it.len(), it.text.chars().count());
            next = it.end;
        }
        assert_eq!(comp.len(), next);
    }

    #[test]
    fn multi_grapheme_symbol_falls_back_to_local() {
        // 一個符號展開成多個字時位置對不上，交給編輯器先展開
        let fx = Fixture::new(WEATHER, &[]);
        let comp = composition("ㄊㄧㄢ ㄑㄧ ^_^");
        let mut local = outcome("天器");
        local.intervals.push(Interval {
            src: Span { start: 2, end: 3 },
            start: 2,
            end: 5,
            text: "^_^".into(),
        });
        let ctx = ConvertCtx {
            dict: &fx.dict,
            string_table: &fx.st,
        };
        let out = merge(vec![local.clone()], ctx, &comp, true, &|_| {
            Some("天氣".into())
        });
        assert_eq!(vec![local], out);
    }

    #[test]
    fn splits_into_fewest_words() {
        let fx = Fixture::new(WEATHER, &[]);
        let comp = composition("ㄐㄧㄣ ㄊㄧㄢ ㄊㄧㄢ ㄑㄧ");
        let out = fx.merge(&comp, "今天天器", true, &|_| Some("今天天氣".into()));
        let words: Vec<_> = out[0].intervals.iter().map(|i| i.text.as_ref()).collect();
        assert_eq!(["今天", "天氣"], words[..]);
    }

    #[test]
    fn glue_joins_neighbouring_words() {
        let fx = Fixture::new(WEATHER, &[]);
        let mut comp = composition("ㄐㄧㄣ ㄊㄧㄢ ㄊㄧㄢ ㄑㄧ");
        comp.set_gap(2, Gap::Glue);
        let out = fx.merge(&comp, "今天天器", true, &|_| Some("今天天氣".into()));
        assert_eq!(1, out[0].intervals.len());
    }

    #[test]
    fn without_remote_text_local_is_untouched() {
        let fx = Fixture::new(WEATHER, &[("今天天氣", "ㄐㄧㄣ ㄊㄧㄢ ㄊㄧㄢ ㄑㄧˋ", 0)]);
        let comp = composition("ㄐㄧㄣ ㄊㄧㄢ ㄊㄧㄢ ㄑㄧ");
        let out = fx.merge(&comp, "今天天器", true, &|_| None);
        assert_eq!(vec![outcome("今天天器")], out);
    }
}
