//! Google 選字引擎與編輯器的整合測試。

use super::{ConversionEngineKind, Editor, EditorBuilder, EditorKeyBehavior, zhuyin_layout::Hsu};
use crate::{
    conversion::remote::testing::{FakeConverter, request, syllables, words},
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

/// 已接上遠端的編輯器。
fn connected_editor(entries: &[(&str, &str)]) -> (Editor, FakeConverter) {
    let mut editor = google_editor(entries, &[]);
    let fake = FakeConverter::default();
    editor.set_remote_converter(fake.boxed());
    (editor, fake)
}

/// 回覆並套用一筆結果。
fn apply(editor: &mut Editor, fake: &FakeConverter, pinyin: &str, context: &str, text: &str) {
    fake.reply(request(pinyin, context), Some(text));
    assert!(editor.remote_pending());
    editor.apply_remote();
}

const ESC: KeyboardEvent = KeyboardEvent::builder()
    .code(keycode::KEY_ESC)
    .ksym(keysym::SYM_ESC)
    .build();
const DOWN: KeyboardEvent = KeyboardEvent::builder()
    .code(keycode::KEY_DOWN)
    .ksym(keysym::SYM_DOWN)
    .build();
const LEFT: KeyboardEvent = KeyboardEvent::builder()
    .code(keycode::KEY_LEFT)
    .ksym(keysym::SYM_LEFT)
    .build();

/// 把「買買」換成相反的聲調，確保遠端結果與本機不同。
fn opposite(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '買' => '賣',
            '賣' => '買',
            '菜' => '彩',
            '彩' => '菜',
            ch => ch,
        })
        .collect()
}

#[test]
fn shows_local_first_then_remote() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let local = ed.display();
    assert_eq!(vec![request("mai cai", "")], fake.take_sent());
    assert!(!ed.remote_pending());
    assert!(!ed.apply_remote());

    let remote = opposite(&local);
    fake.reply(request("mai cai", ""), Some(&remote));
    assert!(ed.remote_pending());
    assert_eq!(local, ed.display(), "套用之前畫面不可改變");
    assert!(ed.apply_remote());
    assert_eq!(remote, ed.display());
    assert!(!ed.remote_pending());
}

#[test]
fn applying_the_same_text_reports_no_change() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let local = ed.display();
    fake.reply(request("mai cai", ""), Some(&local));
    assert!(ed.remote_pending());
    assert!(!ed.apply_remote());
}

#[test]
fn typing_ahead_keeps_applied_prefix() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let remote = opposite(&ed.display());
    apply(&mut ed, &fake, "mai cai", "", &remote);
    type_keys(&mut ed, "a9 ");
    assert_eq!(remote, ed.display().chars().take(2).collect::<String>());
    assert!(fake.take_sent().contains(&request("mai cai mai", "")));
}

#[test]
fn commit_never_applies_unseen_reply() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let local = ed.display();
    fake.reply(request("mai cai", ""), Some(&opposite(&local)));
    type_keys(&mut ed, "\n");
    assert_eq!(local, ed.display_commit());
}

#[test]
fn tab_then_commit_outputs_displayed_text() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let local = ed.display();
    apply(&mut ed, &fake, "mai cai", "", &opposite(&local));
    type_keys(&mut ed, "\t");
    assert_eq!(local, ed.display(), "Tab 應切回本機結果");
    type_keys(&mut ed, "\n");
    assert_eq!(local, ed.display_commit());
    // 下一句不可殘留 Tab 的狀態
    type_keys(&mut ed, "a9h9 ");
    assert_eq!(opposite(&local), ed.display());
}

#[test]
fn tab_then_typing_freezes_displayed_text() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let local = ed.display();
    apply(&mut ed, &fake, "mai cai", "", &opposite(&local));
    type_keys(&mut ed, "\ta9 ");
    fake.take_sent();
    let frozen = |ed: &Editor| ed.display().chars().take(2).collect::<String>();
    assert_eq!(local, frozen(&ed));
    for text in ["買菜買", "賣彩賣"] {
        fake.reply(request("mai cai mai", ""), Some(text));
        ed.apply_remote();
        assert_eq!(local, frozen(&ed));
    }
}

#[test]
fn reply_is_withheld_while_selecting() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let local = ed.display();
    ed.process_keyevent(DOWN);
    assert!(ed.is_selecting());
    fake.reply(request("mai cai", ""), Some(&opposite(&local)));
    assert!(!ed.remote_pending());
    assert!(!ed.apply_remote());
    assert_eq!(local, ed.display());
    ed.process_keyevent(ESC);
    assert!(ed.remote_pending());
}

#[test]
fn reply_is_withheld_while_cycling_with_tab() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 \t");
    let shown = ed.display();
    fake.reply(request("mai cai", ""), Some(&opposite(&shown)));
    assert!(!ed.remote_pending());
    assert_eq!(shown, ed.display());
}

#[test]
fn insert_in_middle_keeps_alignment() {
    let entries = &[
        ("買", "ㄇㄞˇ"),
        ("賣", "ㄇㄞˋ"),
        ("菜", "ㄘㄞˋ"),
        ("彩", "ㄘㄞˇ"),
        ("好", "ㄏㄠˇ"),
        ("號", "ㄏㄠˋ"),
    ];
    let (mut ed, fake) = connected_editor(entries);
    type_keys(&mut ed, "a9h9 ");
    apply(&mut ed, &fake, "mai cai", "", "賣彩");
    ed.process_keyevent(LEFT);
    type_keys(&mut ed, "cl ");
    assert!(["賣好彩", "賣號彩"].contains(&ed.display().as_str()));
    assert!(fake.take_sent().contains(&request("mai hao cai", "")));
    // 插入前送出的請求晚到，不可套到新的內容上
    fake.reply(request("mai cai", ""), Some("買菜"));
    ed.apply_remote();
    assert!(["賣好彩", "賣號彩"].contains(&ed.display().as_str()));
    apply(&mut ed, &fake, "mai hao cai", "", "買好菜");
    assert_eq!("買好菜", ed.display());
}

#[test]
fn deleting_keeps_remaining_text() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9a9 ");
    let remote = opposite(&ed.display());
    apply(&mut ed, &fake, "mai cai mai", "", &remote);
    let head: String = remote.chars().take(2).collect();
    ed.process_keyevent(BACKSPACE);
    assert_eq!(head, ed.display());
}

#[test]
fn history_is_untouched() {
    let (mut ed, fake) = connected_editor(TONES);
    let history = |ed: &Editor| {
        let mut buf = vec![];
        ed.shared
            .dict
            .user_history
            .to_writer(&ed.shared.string_table, &mut buf)
            .unwrap();
        buf
    };
    let before = history(&ed);
    type_keys(&mut ed, "a9h9 ");
    let remote = opposite(&ed.display());
    apply(&mut ed, &fake, "mai cai", "", &remote);
    type_keys(&mut ed, "\n");
    assert_eq!(remote, ed.display_commit());
    assert_eq!(before, history(&ed));
}

#[test]
fn suspended_sends_no_request_and_uses_local() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 ");
    let local = ed.display();
    apply(&mut ed, &fake, "mai cai", "", &opposite(&local));
    ed.set_editor_options(|opt| opt.remote_suspended = true);
    fake.take_sent();
    ed.clear();
    type_keys(&mut ed, "a9h9 a9h9 ");
    assert!(fake.take_sent().is_empty());
    assert_eq!(local, ed.display().chars().take(2).collect::<String>());
}

#[test]
fn prefer_user_option_is_applied() {
    let entries = &[
        ("王", "ㄨㄤˊ"),
        ("小", "ㄒㄧㄠˇ"),
        ("曉", "ㄒㄧㄠˇ"),
        ("明", "ㄇㄧㄥˊ"),
    ];
    let mut ed = google_editor(entries, &[("王曉明", "ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ")]);
    let fake = FakeConverter::default();
    ed.set_remote_converter(fake.boxed());
    type_keys(&mut ed, "j;vulau/ ");
    apply(&mut ed, &fake, "wang xiao ming", "", "王小明");
    assert_eq!("王曉明", ed.display());
    ed.set_editor_options(|opt| opt.remote_prefer_user_phrases = false);
    assert_eq!("王小明", ed.display());
}

#[test]
fn converter_survives_engine_switch() {
    let (mut ed, fake) = connected_editor(TONES);
    for kind in [
        ConversionEngineKind::ChewingEngine,
        ConversionEngineKind::GoogleEngine,
    ] {
        ed.set_editor_options(|opt| opt.conversion_engine = kind);
    }
    type_keys(&mut ed, "a9h9 ");
    assert_eq!(vec![request("mai cai", "")], fake.take_sent());
}

#[test]
fn late_reply_after_commit_is_harmless() {
    let (mut ed, fake) = connected_editor(TONES);
    type_keys(&mut ed, "a9h9 \n");
    fake.reply(request("mai cai", ""), Some("賣彩"));
    assert!(!ed.remote_pending());
    assert!(!ed.apply_remote());
    type_keys(&mut ed, "h9a9 ");
    assert!(!ed.remote_pending(), "先前的回應不應觸發畫面更新");
    assert_eq!(2, ed.display().chars().count());
}

#[test]
fn applied_text_becomes_context_of_next_segment() {
    let (mut ed, fake) = connected_editor(TONES);
    // 以斷點隔開兩段，第二段以第一段套用後的字為前文
    type_keys(&mut ed, "a9h9 ");
    apply(&mut ed, &fake, "mai cai", "", "賣彩");
    ed.shared
        .com
        .insert(crate::conversion::Symbol::from(syllables("ㄇㄞ")[0]));
    ed.shared.com.move_cursor(2);
    ed.shared.com.insert_break();
    ed.shared.com.move_cursor_to_end();
    fake.take_sent();
    type_keys(&mut ed, "h9 ");
    assert_eq!(Some(&request("mai cai", "賣彩")), fake.take_sent().last());
}

#[test]
fn other_engines_never_request() {
    for kind in [
        ConversionEngineKind::SimpleEngine,
        ConversionEngineKind::ChewingEngine,
        ConversionEngineKind::FuzzyChewingEngine,
    ] {
        let (mut ed, fake) = connected_editor(TONES);
        ed.set_editor_options(|opt| opt.conversion_engine = kind);
        type_keys(&mut ed, "a94h94");
        assert!(fake.take_sent().is_empty(), "{kind:?}");
        assert!(!ed.remote_pending());
    }
}

const BACKSPACE: KeyboardEvent = KeyboardEvent::builder()
    .code(keycode::KEY_BACKSPACE)
    .ksym(keysym::SYM_BACKSPACE)
    .build();

#[test]
fn offline_editing_equals_fuzzy_engine() {
    // 「賣菜」成詞，後面接「菜」時本機引擎應能改選前一個字
    let entries = &[
        ("買", "ㄇㄞˇ"),
        ("賣", "ㄇㄞˋ"),
        ("好", "ㄏㄠˇ"),
        ("菜", "ㄘㄞˋ"),
        ("賣菜", "ㄇㄞˋ ㄘㄞˋ"),
        ("好買", "ㄏㄠˇ ㄇㄞˇ"),
    ];
    let mut google = google_editor(entries, &[]);
    let mut fuzzy = google_editor(entries, &[]);
    fuzzy.set_editor_options(|opt| {
        opt.conversion_engine = ConversionEngineKind::FuzzyChewingEngine;
    });
    let key = |key| map_ascii(&QWERTY_MAP, key);
    let mut events: Vec<KeyboardEvent> = b"cla9cl ".iter().map(|k| key(*k)).collect();
    events.push(BACKSPACE);
    events.extend(b"h9 ".iter().map(|k| key(*k)));
    events.extend([LEFT, LEFT]);
    events.extend(b"cl ".iter().map(|k| key(*k)));
    for (i, ev) in events.into_iter().enumerate() {
        google.process_keyevent(ev);
        fuzzy.process_keyevent(ev);
        assert_eq!(fuzzy.display(), google.display(), "第 {i} 鍵");
    }
    assert_eq!(4, google.display().chars().count());
}
