//! 決定哪些音節要送到遠端，以及每一段附帶的前文。

use std::ops::Range;

use super::{RemoteRequest, to_pinyin};
use crate::conversion::{Composition, Gap};

/// 一段最多的音節數。遠端處理過長的輸入時，字數會與音節數不符。
const MAX_CHUNK: usize = 20;
/// 前文最多的字數。
const MAX_CONTEXT: usize = 10;

/// 找出連續的音節區，以符號、使用者選過的字與斷點為界。
pub(super) fn runs(comp: &Composition) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = vec![];
    for (i, sym) in comp.symbols().iter().enumerate() {
        let selected = comp
            .selections()
            .iter()
            .any(|sel| sel.start <= i && i < sel.end);
        if !sym.is_syllable() || selected {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == i && comp.gap(i) != Some(Gap::Break) => run.end = i + 1,
            _ => runs.push(i..i + 1),
        }
    }
    runs
}

/// 需要查詢的音節範圍，依位置排序。
///
/// 過長的音節區從頭開始每 [`MAX_CHUNK`] 個切一段，繼續打字時前面的段不會改變。
pub(crate) fn chunks(comp: &Composition) -> Vec<Range<usize>> {
    runs(comp)
        .into_iter()
        .flat_map(|run| {
            run.clone()
                .step_by(MAX_CHUNK)
                .map(move |start| start..run.end.min(start + MAX_CHUNK))
        })
        .collect()
}

/// 產生一段音節的請求。`chars` 為每個符號目前顯示的字。
///
/// 只有一個音節又沒有前文時，遠端沒有更多資訊可以判斷，回傳 `None`。
pub(crate) fn request_for(
    comp: &Composition,
    chars: &[String],
    range: &Range<usize>,
) -> Option<RemoteRequest> {
    let context = context_before(chars, range.start);
    if range.len() == 1 && context.is_empty() {
        return None;
    }
    let pinyin = comp.symbols()[range.clone()]
        .iter()
        .map(|sym| sym.to_syllable().and_then(to_pinyin))
        .collect::<Option<Vec<_>>>()?;
    Some(RemoteRequest { pinyin, context })
}

fn context_before(chars: &[String], start: usize) -> String {
    let count = chars[..start]
        .iter()
        .rev()
        .take(MAX_CONTEXT)
        .take_while(|ch| is_han(ch))
        .count();
    chars[start - count..start].concat()
}

fn is_han(text: &str) -> bool {
    text.chars().next().is_some_and(|ch| {
        matches!(ch,
            '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{323AF}')
    })
}

#[cfg(test)]
mod tests {
    use super::{chunks, request_for};
    use crate::{
        conversion::{
            Composition, Gap, Selection, SelectionKind, Symbol,
            remote::{RemoteRequest, testing::composition},
        },
        dictionary::WordId,
    };

    fn chars(text: &str) -> Vec<String> {
        text.chars().map(String::from).collect()
    }

    fn select(comp: &mut Composition, start: usize, end: usize, kind: SelectionKind) {
        comp.push_selection(Selection {
            start,
            end,
            wid: WordId(1),
            kind,
        });
    }

    #[test]
    fn splits_at_symbols() {
        let comp = composition("ㄨㄛ ㄒㄧㄤ ㄑㄩ , ㄋㄚ ㄌㄧ");
        assert_eq!(vec![0..3, 4..6], chunks(&comp));
    }

    #[test]
    fn splits_at_manual_and_auto_selections() {
        for kind in [SelectionKind::Manual, SelectionKind::Auto] {
            let mut comp = composition("ㄨㄛ ㄒㄧㄤ ㄑㄩ");
            select(&mut comp, 1, 2, kind);
            assert_eq!(vec![0..1, 2..3], chunks(&comp));
        }
    }

    #[test]
    fn splits_at_breaks() {
        let mut comp = composition("ㄨㄛ ㄒㄧㄤ ㄑㄩ");
        comp.set_gap(1, Gap::Break);
        assert_eq!(vec![0..1, 1..3], chunks(&comp));
    }

    #[test]
    fn splits_every_twenty_from_run_start() {
        let mut comp = composition(",");
        for _ in 0..45 {
            comp.push(Symbol::from(
                "ㄕ".parse::<crate::zhuyin::Syllable>().unwrap(),
            ));
        }
        assert_eq!(vec![1..21, 21..41, 41..46], chunks(&comp));
    }

    #[test]
    fn context_takes_nearest_ten_han() {
        let mut comp = composition("ㄕ ㄕ ㄕ ㄕ ㄕ ㄕ ㄕ ㄕ ㄕ ㄕ ㄕ ㄕ ㄏㄠ ㄇㄚ");
        comp.set_gap(12, Gap::Break);
        assert_eq!(
            Some(RemoteRequest {
                pinyin: vec!["hao".into(), "ma".into()],
                context: "三四五六七八九十甲乙".into(),
            }),
            request_for(&comp, &chars("一二三四五六七八九十甲乙好嗎"), &(12..14))
        );
    }

    #[test]
    fn context_stops_at_non_han() {
        let comp = composition("ㄏㄠ a ㄏㄠ ㄇㄚ");
        let req = request_for(&comp, &chars("好a好嗎"), &(2..4)).unwrap();
        assert_eq!("", req.context);
    }

    #[test]
    fn lone_syllable_without_context_is_skipped() {
        assert_eq!(None, request_for(&composition("ㄕ"), &chars("是"), &(0..1)));
        let mut comp = composition("ㄎㄠ ㄕ");
        comp.set_gap(1, Gap::Break);
        assert!(request_for(&comp, &chars("考試"), &(1..2)).is_some());
    }
}
