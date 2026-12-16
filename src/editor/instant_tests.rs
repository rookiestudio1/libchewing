//! 即時候選模式的整合測試。

use super::{
    ConversionEngineKind, Editor, EditorBuilder, EditorKeyBehavior, InstantView,
    instant::Confirmed, zhuyin_layout::Hsu,
};
use crate::{
    conversion::{
        Selection, SelectionKind, Symbol,
        remote::testing::{syllables, words},
    },
    input::{
        KeyboardEvent,
        keymap::{QWERTY_MAP, map_ascii},
        keysym::*,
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

/// 逐鍵輸入，`' '` 為空白鍵。回傳最後一鍵的結果。
fn type_keys(ed: &mut Editor, keys: &str) -> EditorKeyBehavior {
    for key in keys.bytes() {
        ed.process_keyevent(map_ascii(&QWERTY_MAP, key));
    }
    ed.last_key_behavior()
}

/// 按下不會產生文字的鍵。
fn press(ed: &mut Editor, ksym: Keysym) -> EditorKeyBehavior {
    ed.process_keyevent(KeyboardEvent::builder().ksym(ksym).build())
}

fn view(ed: &Editor) -> InstantView {
    ed.instant_view().expect("即時候選應該有作用")
}

fn preedit(ed: &Editor) -> String {
    view(ed).preedit
}

fn highlight_text(ed: &Editor) -> String {
    let view = view(ed);
    view.items[view.highlighted].clone()
}

/// 以 → 移到指定的候選。
fn move_to(ed: &mut Editor, text: &str) {
    while highlight_text(ed) != text {
        let before = view(ed);
        press(ed, SYM_RIGHT);
        assert_ne!(before, view(ed), "找不到候選「{text}」");
    }
}

#[test]
fn initials_show_and_commit_china() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5eb"); // ㄓㄍㄖ，不結束最後一個音節
    let shown = view(&ed);
    assert_eq!("ㄓ ㄍ ㄖ", shown.preedit);
    assert_eq!(0, shown.confirmed_len);
    assert!(shown.has_sentence);
    let at = shown.items.iter().position(|w| w == "中國人").unwrap();
    for _ in 0..at {
        press(&mut ed, SYM_RIGHT);
    }
    assert_eq!("中國人", highlight_text(&ed));
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("中國人", ed.display_commit());
    assert_eq!("", preedit(&ed));
    assert!(view(&ed).items.is_empty());
    assert_eq!(0, view(&ed).total_pages);
}

#[test]
fn leading_word_is_confirmed_and_rest_continues() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5eb");
    move_to(&mut ed, "中國");
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_RETURN));
    let shown = view(&ed);
    assert_eq!("中國ㄖ", shown.preedit);
    assert_eq!("中國".len(), shown.confirmed_len);
    assert_eq!("人", highlight_text(&ed));
    type_keys(&mut ed, "p6"); // ㄖ 還沒完成，可以接著打成 ㄖㄣˊ
    assert_eq!("中國ㄖㄣˊ", preedit(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("中國人", ed.display_commit());
}

#[test]
fn every_candidate_commits_its_own_text() {
    let mut ed = instant_editor(CHINA, &[]);
    ed.set_editor_options(|opt| {
        opt.candidates_per_page = 2;
        opt.candidates_per_row = 2;
    });
    type_keys(&mut ed, "5eb");
    let total = ed.shared.instant.entries.len();
    assert!(view(&ed).total_pages > 1);
    for at in 0..total {
        ed.clear();
        type_keys(&mut ed, "5eb");
        for _ in 0..at {
            press(&mut ed, SYM_RIGHT);
        }
        let want = highlight_text(&ed);
        assert_eq!(want, texts(&ed)[at]);
        if press(&mut ed, SYM_RETURN) == EditorKeyBehavior::Commit {
            assert_eq!(want, ed.display_commit());
        } else {
            let shown = view(&ed);
            assert_eq!(want, shown.preedit[..shown.confirmed_len]);
        }
    }
}

#[test]
fn pages_are_reported() {
    let mut ed = instant_editor(CHINA, &[]);
    ed.set_editor_options(|opt| {
        opt.candidates_per_page = 2;
        opt.candidates_per_row = 2;
    });
    type_keys(&mut ed, "5eb");
    let words = ed.shared.instant.entries.len() - 1;
    let first = view(&ed);
    assert_eq!(
        (0, 3, 0),
        (first.page, first.items.len(), first.highlighted)
    );
    assert_eq!(words.div_ceil(2), first.total_pages);
    press(&mut ed, SYM_PAGEDOWN);
    let second = view(&ed);
    assert!(!second.has_sentence);
    assert_eq!(
        (1, 2, 0),
        (second.page, second.items.len(), second.highlighted)
    );
    press(&mut ed, SYM_HOME);
    assert_eq!(first, view(&ed));
}

#[test]
fn impossible_syllable_is_not_dropped() {
    let entries = &[("下午", "ㄒㄧㄚˋ ㄨˇ"), ("下", "ㄒㄧㄚˋ"), ("午", "ㄨˇ")];
    let mut ed = instant_editor(entries, &[]);
    type_keys(&mut ed, "vj");
    assert_eq!("ㄒ ㄨ", preedit(&ed));
    assert!(texts(&ed).contains(&"下午"));
}

/// 「崩」讓 ㄅㄥ 成立，但沒有 ㄅㄥˊ。
fn china_and_collapse() -> Vec<(&'static str, &'static str)> {
    [CHINA, &[("崩", "ㄅㄥ")]].concat()
}

#[test]
fn invalid_tail_is_kept() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    assert_eq!(EditorKeyBehavior::Bell, type_keys(&mut ed, "5e1/6"));
    assert_eq!("ㄓ ㄍ ㄅㄥˊ", preedit(&ed));
    let first = highlight_text(&ed);
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_RETURN));
    assert_eq!(format!("{first}ㄅㄥˊ"), preedit(&ed));
    assert_eq!(EditorKeyBehavior::Bell, press(&mut ed, SYM_RETURN));
    assert_eq!(format!("{first}ㄅㄥˊ"), preedit(&ed));
}

#[test]
fn space_ends_syllable_and_never_inserts_space() {
    let entries = &[("台", "ㄊㄞˊ"), ("灣", "ㄨㄢ"), ("圖", "ㄊㄨˊ")];
    let mut ed = instant_editor(entries, &[]);
    type_keys(&mut ed, "w j");
    assert_eq!("ㄊ ㄨ", preedit(&ed));
    type_keys(&mut ed, " ");
    let shown = view(&ed);
    assert_eq!(EditorKeyBehavior::Absorb, type_keys(&mut ed, " "));
    assert_eq!(EditorKeyBehavior::Absorb, type_keys(&mut ed, " "));
    assert_eq!(shown, view(&ed));
}

#[test]
fn digits_are_zhuyin_not_selection() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e1");
    assert_eq!("ㄓ ㄍ ㄅ", preedit(&ed));
}

#[test]
fn escape_clears_everything() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5eb");
    move_to(&mut ed, "中國");
    press(&mut ed, SYM_RETURN);
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_ESC));
    assert_eq!("", preedit(&ed));
    assert_eq!(0, view(&ed).confirmed_len);
    assert_eq!("", ed.display_commit());
}

#[test]
fn tab_end_delete_do_nothing() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5eb");
    press(&mut ed, SYM_RIGHT);
    let shown = view(&ed);
    for key in [SYM_TAB, SYM_END, SYM_DELETE] {
        assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, key));
        assert_eq!(shown, view(&ed));
    }
}

#[test]
fn abbreviation_is_committed_whole() {
    let mut ed = instant_editor(CHINA, &[("中華民國", "ㄓ ㄍ")]);
    type_keys(&mut ed, "5eb");
    move_to(&mut ed, "中華民國");
    press(&mut ed, SYM_RETURN);
    assert_eq!("中華民國ㄖ", preedit(&ed));
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("中華民國人", ed.display_commit());
}

#[test]
fn empty_editor_ignores_navigation() {
    let mut ed = instant_editor(CHINA, &[]);
    for key in [
        SYM_LEFT,
        SYM_RIGHT,
        SYM_UP,
        SYM_DOWN,
        SYM_RETURN,
        SYM_ESC,
        SYM_BACKSPACE,
    ] {
        assert_eq!(EditorKeyBehavior::Ignore, press(&mut ed, key));
    }
}

#[test]
fn disabled_option_has_no_view() {
    let mut off = instant_editor(CHINA, &[]);
    off.set_editor_options(|opt| opt.instant_candidates = false);
    assert_eq!(None, off.instant_view());
    let mut hsu = instant_editor(CHINA, &[]);
    hsu.set_syllable_editor(Box::new(Hsu::new()));
    assert_eq!(None, hsu.instant_view());
    let mut standard = instant_editor(CHINA, &[]);
    standard.set_editor_options(|opt| opt.conversion_engine = ConversionEngineKind::ChewingEngine);
    assert_eq!(None, standard.instant_view());
}
