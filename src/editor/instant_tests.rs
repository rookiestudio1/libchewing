//! 即時候選模式的整合測試。

use super::{ConversionEngineKind, Editor, EditorBuilder, instant::Confirmed};
use crate::{
    conversion::{
        Selection, SelectionKind, Symbol,
        remote::testing::{syllables, words},
    },
    user::UserDict,
};

/// 開啟即時候選的編輯器；`user_words` 為自訂詞（詞, 注音）。
fn instant_editor(entries: &[(&str, &str)], user_words: &[(&str, &str)]) -> Editor {
    let (mut string_table, static_dict) = words(entries);
    let mut user_dict = UserDict::new();
    for (word, zhuyin) in user_words {
        user_dict.insert(&syllables(zhuyin), string_table.intern(word));
    }
    let mut editor = EditorBuilder::new()
        .string_table(string_table)
        .static_dict(static_dict)
        .user_dict(user_dict)
        .build();
    editor.set_editor_options(|opt| {
        opt.conversion_engine = ConversionEngineKind::FuzzyChewingEngine;
        opt.instant_candidates = true;
    });
    editor
}

const CHINA: &[(&str, &str)] = &[
    ("中國人", "ㄓㄨㄥ ㄍㄨㄛˊ ㄖㄣˊ"),
    ("這個人", "ㄓㄜˋ ㄍㄜ˙ ㄖㄣˊ"),
    ("中國", "ㄓㄨㄥ ㄍㄨㄛˊ"),
    ("這個", "ㄓㄜˋ ㄍㄜ˙"),
    ("中", "ㄓㄨㄥ"),
    ("國", "ㄍㄨㄛˊ"),
    ("這", "ㄓㄜˋ"),
    ("個", "ㄍㄜ˙"),
    ("人", "ㄖㄣˊ"),
];

/// 直接放入已完成的音節與未完成的音節，並計算候選。
fn fill(ed: &mut Editor, completed: &str, pending: &str) {
    for syl in syllables(completed) {
        ed.shared.com.insert(Symbol::from(syl));
    }
    if let Some(syl) = syllables(pending).first() {
        ed.shared.syl.load(*syl);
    }
    ed.shared.refresh_instant();
}

fn texts(ed: &Editor) -> Vec<&str> {
    let entries = &ed.shared.instant.entries;
    entries.iter().map(|e| &*e.text).collect()
}

/// 每個候選涵蓋的起點與終點。
fn spans(ed: &Editor) -> Vec<(usize, usize)> {
    let entries = &ed.shared.instant.entries;
    entries
        .iter()
        .map(|e| {
            let (first, last) = (e.pieces.first().unwrap(), e.pieces.last().unwrap());
            (first.0.start, last.0.end)
        })
        .collect()
}

#[test]
fn pending_syllable_is_included() {
    let mut ed = instant_editor(CHINA, &[]);
    fill(&mut ed, "ㄓ ㄍ", "ㄖ");
    assert!(texts(&ed).contains(&"中國人"));
    assert!(texts(&ed).contains(&"這個人"));
    assert_eq!((0, 3), spans(&ed)[0]);
}

#[test]
fn words_go_from_long_to_short_without_duplicates() {
    let mut ed = instant_editor(CHINA, &[]);
    fill(&mut ed, "ㄓ ㄍ", "ㄖ");
    let ends: Vec<_> = spans(&ed)[1..].iter().map(|s| s.1).collect();
    assert!(ends.is_sorted_by(|a, b| a >= b), "{ends:?}");
    assert_eq!(1, *ends.last().unwrap());
    let mut unique = texts(&ed);
    unique.sort();
    unique.dedup();
    assert_eq!(texts(&ed).len(), unique.len());
}

#[test]
fn confirmed_word_is_excluded() {
    let mut ed = instant_editor(CHINA, &[]);
    fill(&mut ed, "ㄓ ㄍ ㄖ", "");
    let wid = ed.shared.string_table.intern("中國");
    ed.shared.com.select(Selection {
        start: 0,
        end: 2,
        wid,
        kind: SelectionKind::Manual,
    });
    ed.shared.instant.confirmed.push(Confirmed {
        span: 0..2,
        text: "中國".into(),
        is_symbol: false,
    });
    ed.shared.refresh_instant();
    assert_eq!(vec!["人"], texts(&ed));
    assert_eq!(vec![(2, 3)], spans(&ed));
}

#[test]
fn unknown_pending_syllable_is_left_out() {
    let mut ed = instant_editor(CHINA, &[]);
    fill(&mut ed, "ㄓ ㄍ", "ㄅㄥˊ");
    assert_eq!((0, 2), spans(&ed)[0]);
}

#[test]
fn leading_symbol_is_confirmed() {
    let mut ed = instant_editor(CHINA, &[]);
    ed.shared.insert_grapheme("，");
    fill(&mut ed, "", "ㄖ");
    let confirmed = &ed.shared.instant.confirmed;
    assert_eq!(1, confirmed.len());
    assert_eq!("，", confirmed[0].text);
    assert!(confirmed[0].is_symbol);
    assert_eq!(vec![(1, 2)], spans(&ed));
}

#[test]
fn highlight_resets_only_when_content_changes() {
    let mut ed = instant_editor(CHINA, &[]);
    fill(&mut ed, "ㄓ ㄍ", "");
    ed.shared.instant.highlight = 2;
    ed.shared.refresh_instant();
    assert_eq!(2, ed.shared.instant.highlight);
    fill(&mut ed, "ㄖ", "");
    assert_eq!(0, ed.shared.instant.highlight);
}
