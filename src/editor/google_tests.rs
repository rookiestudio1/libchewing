//! Google 選字引擎與編輯器的整合測試。

use super::{ConversionEngineKind, Editor, EditorBuilder, EditorKeyBehavior, zhuyin_layout::Hsu};
use crate::{
    conversion::remote::testing::{syllables, words},
    input::{
        KeyboardEvent, keycode,
        keymap::{QWERTY_MAP, map_ascii},
        keysym,
    },
    user::UserDict,
};

/// 建立使用 Google 引擎的編輯器；`user_words` 為自訂詞（詞, 注音）。
fn google_editor(entries: &[(&str, &str)], user_words: &[(&str, &str)]) -> Editor {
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
    editor.set_editor_options(|opt| opt.conversion_engine = ConversionEngineKind::GoogleEngine);
    editor
}

/// 逐鍵輸入。`' '` 為空白鍵、`'\n'` 為 Enter、`'\t'` 為 Tab。
fn type_keys(editor: &mut Editor, keys: &str) {
    for key in keys.bytes() {
        editor.process_keyevent(match key {
            b'\n' => special_key(keycode::KEY_ENTER, keysym::SYM_RETURN),
            b'\t' => special_key(keycode::KEY_TAB, keysym::SYM_TAB),
            key => map_ascii(&QWERTY_MAP, key),
        });
    }
}

fn special_key(code: keycode::Keycode, ksym: keysym::Keysym) -> KeyboardEvent {
    KeyboardEvent::builder().code(code).ksym(ksym).build()
}

const HELLO: &[(&str, &str)] = &[("你", "ㄋㄧˇ"), ("好", "ㄏㄠˇ"), ("你好", "ㄋㄧˇ ㄏㄠˇ")];

#[test]
fn toneless_typing_splits_syllables() {
    let mut ed = google_editor(HELLO, &[]);
    type_keys(&mut ed, "sucl ");
    assert_eq!("你好", ed.display());
}

#[test]
fn impossible_merge_splits_immediately() {
    // 沒有 ㄓㄧ 開頭的音節，接上 ㄧ 時就要切開
    let mut ed = google_editor(
        &[("只", "ㄓˇ"), ("要", "ㄧㄠˋ"), ("只要", "ㄓˇ ㄧㄠˋ")],
        &[],
    );
    type_keys(&mut ed, "5ul ");
    assert_eq!("只要", ed.display());
}

#[test]
fn valid_merge_stays_merged_until_space() {
    let entries = &[("是", "ㄕˋ"), ("我", "ㄨㄛˇ"), ("說", "ㄕㄨㄛ")];
    let mut ed = google_editor(entries, &[]);
    type_keys(&mut ed, "gji ");
    assert_eq!(1, ed.len());
    ed.clear();
    type_keys(&mut ed, "g ji ");
    assert_eq!(2, ed.len());
}

#[test]
fn unknown_syllable_is_not_dropped() {
    // 詞庫沒有 ㄈ 開頭的字
    let mut ed = google_editor(HELLO, &[]);
    type_keys(&mut ed, "zs");
    assert_eq!("ㄈ", ed.syllable_buffer_display());
    assert_eq!(EditorKeyBehavior::Bell, ed.last_key_behavior());
    assert!(ed.is_empty());
}

#[test]
fn enter_converts_first_then_commits() {
    let mut ed = google_editor(HELLO, &[]);
    type_keys(&mut ed, "sucl\n");
    assert_eq!("你好", ed.display());
    assert_eq!("", ed.display_commit());
    assert_eq!("", ed.syllable_buffer_display());
    type_keys(&mut ed, "\n");
    assert_eq!("你好", ed.display_commit());
}

#[test]
fn enter_on_unknown_syllable_keeps_bopomofo() {
    let mut ed = google_editor(HELLO, &[]);
    type_keys(&mut ed, "z\n");
    assert_eq!("ㄈ", ed.syllable_buffer_display());
    assert!(ed.is_empty());
    assert_eq!(EditorKeyBehavior::Bell, ed.last_key_behavior());
}

#[test]
fn hsu_layout_requires_explicit_end_key() {
    // 許氏的 n 可以是 ㄋ 或 ㄣ，不可提早切成 ㄒㄧ＋ㄋ
    let mut ed = google_editor(&[("新", "ㄒㄧㄣ"), ("西", "ㄒㄧ"), ("你", "ㄋㄧˇ")], &[]);
    ed.set_syllable_editor(Box::new(Hsu::new()));
    type_keys(&mut ed, "cen ");
    assert_eq!("新", ed.display());
}

#[test]
fn fuzzy_engine_enter_still_outputs_bopomofo() {
    let mut ed = google_editor(HELLO, &[]);
    ed.set_editor_options(|opt| {
        opt.conversion_engine = ConversionEngineKind::FuzzyChewingEngine;
    });
    type_keys(&mut ed, "su\n");
    assert_eq!("ㄋㄧ", ed.display());
}

const TONES: &[(&str, &str)] = &[
    ("買", "ㄇㄞˇ"),
    ("賣", "ㄇㄞˋ"),
    ("菜", "ㄘㄞˋ"),
    ("彩", "ㄘㄞˇ"),
];

#[test]
fn evaluate_remote_merges_without_changing_editor() {
    let mut ed = google_editor(TONES, &[]);
    type_keys(&mut ed, "a94h9 ");
    let before = ed.display();
    let outcomes = ed.evaluate_remote(&|req| {
        assert_eq!(["mai", "cai"], req.pinyin[..]);
        Some("賣菜".into())
    });
    let text: String = outcomes[0].intervals.iter().map(|it| &*it.text).collect();
    assert_eq!("賣菜", text);
    assert_eq!(before, ed.display());
}
