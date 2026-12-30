//! 即時候選模式修改句子中間的詞的整合測試。

use super::{
    Editor, EditorKeyBehavior,
    instant_tests::{instant_editor, move_to, preedit, press, type_keys, view},
};
use crate::input::{KeyboardEvent, keysym::*};

const CITY: &[(&str, &str)] = &[
    ("哪個", "ㄋㄚˇ ㄍㄜˋ"),
    ("程式", "ㄔㄥˊ ㄕˋ"),
    ("造成", "ㄗㄠˋ ㄔㄥˊ"),
    ("哪", "ㄋㄚˇ"),
    ("個", "ㄍㄜˋ"),
    ("城", "ㄔㄥˊ"),
    ("成", "ㄔㄥˊ"),
    ("市", "ㄕˋ"),
    ("是", "ㄕˋ"),
    ("造", "ㄗㄠˋ"),
];

/// 打完「哪個城市造成」的編輯器。「城市」是自訂詞，所以排在「程式」前面。
fn city() -> Editor {
    let mut ed = instant_editor(CITY, &[("城市", "ㄔㄥˊ ㄕˋ")]);
    type_keys(&mut ed, "s83ek4t/6g4yl4t/6");
    assert_eq!("哪個城市造成", view(&ed).items[0]);
    ed
}

/// 按 `n` 次 Ctrl＋`ksym`，回傳最後一次的結果。
fn ctrl(ed: &mut Editor, ksym: Keysym, n: usize) -> EditorKeyBehavior {
    for _ in 0..n {
        ed.process_keyevent(KeyboardEvent::builder().ksym(ksym).control().build());
    }
    ed.last_key_behavior()
}

/// 第一個候選，也就是整句。
fn sentence(ed: &Editor) -> String {
    view(ed).items[0].clone()
}

#[test]
fn ctrl_left_moves_one_character() {
    let mut ed = city();
    let before = preedit(&ed);
    for want in [
        "哪個城市造【成】",
        "哪個城市【造】成",
        "哪個城【市】造成",
        "哪個【城】市造成",
        "哪【個】城市造成",
        "【哪】個城市造成",
        "【哪】個城市造成",
    ] {
        assert_eq!(EditorKeyBehavior::Absorb, ctrl(&mut ed, SYM_LEFT, 1));
        let shown = view(&ed);
        assert_eq!(want, shown.items[0]);
        assert!(shown.has_sentence);
        assert_eq!(1, shown.highlighted);
        assert_eq!(before, shown.preedit);
    }
}

#[test]
fn lists_words_starting_at_the_character() {
    let mut ed = city();
    ctrl(&mut ed, SYM_LEFT, 4);
    let mut words = view(&ed).items[1..].to_vec();
    let lengths: Vec<_> = words.iter().map(|w| w.chars().count()).collect();
    assert!(lengths.is_sorted_by(|a, b| a >= b), "{words:?}");
    words.sort();
    let mut want = ["城市", "程式", "城", "成"];
    want.sort();
    assert_eq!(want[..], words);
}

#[test]
fn ctrl_right_moves_back_and_leaves() {
    let mut ed = city();
    let before = view(&ed);
    ctrl(&mut ed, SYM_RIGHT, 1);
    assert_eq!(before, view(&ed), "不在修改中時沒有作用");
    ctrl(&mut ed, SYM_LEFT, 2);
    ctrl(&mut ed, SYM_RIGHT, 1);
    assert_eq!("哪個城市造【成】", sentence(&ed));
    assert_eq!(EditorKeyBehavior::Absorb, ctrl(&mut ed, SYM_RIGHT, 1));
    assert_eq!(before, view(&ed));
}

#[test]
fn escape_and_backspace_only_cancel() {
    for key in [SYM_ESC, SYM_BACKSPACE, SYM_TAB, SYM_DELETE] {
        let mut ed = city();
        let before = view(&ed);
        ctrl(&mut ed, SYM_LEFT, 4);
        assert_ne!(before, view(&ed));
        assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, key));
        assert_eq!(before, view(&ed));
    }
}

#[test]
fn typing_leaves_editing_first() {
    let mut ed = city();
    ctrl(&mut ed, SYM_LEFT, 4);
    type_keys(&mut ed, "s8");
    assert!(!sentence(&ed).contains('【'));
    assert!(preedit(&ed).ends_with("ㄔㄥˊ ㄋㄚ"), "{}", preedit(&ed));
}

#[test]
fn modifier_keys_keep_editing() {
    let mut ed = city();
    ctrl(&mut ed, SYM_LEFT, 4);
    let before = view(&ed);
    for key in [
        SYM_LEFTSHIFT,
        SYM_RIGHTSHIFT,
        SYM_LEFTCTRL,
        SYM_RIGHTCTRL,
        SYM_LEFTALT,
        SYM_RIGHTALT,
    ] {
        press(&mut ed, key);
        assert_eq!(before, view(&ed));
    }
    assert!(before.items[0].contains('【'));
}

#[test]
fn unchanged_options_keep_editing() {
    let mut ed = city();
    ctrl(&mut ed, SYM_LEFT, 4);
    ed.set_editor_options(|_| {});
    assert_eq!("哪個【城】市造成", sentence(&ed));
}

#[test]
fn final_text_has_no_mark() {
    let mut ed = city();
    ctrl(&mut ed, SYM_LEFT, 4);
    assert!(sentence(&ed).contains('【'));
    assert_eq!(Some("哪個城市造成".to_owned()), ed.instant_final_text());
    ed.commit().unwrap();
    assert_eq!("哪個城市造成", ed.display_commit());
}

#[test]
fn skips_punctuation() {
    let mut ed = instant_editor(CITY, &[("城市", "ㄔㄥˊ ㄕˋ")]);
    type_keys(&mut ed, "s83ek4");
    ed.shared.insert_grapheme("，");
    type_keys(&mut ed, "t/6g4");
    ctrl(&mut ed, SYM_LEFT, 3);
    assert_eq!("哪【個】，城市", sentence(&ed));
}

#[test]
fn nothing_to_edit() {
    let mut ed = instant_editor(CITY, &[]);
    assert_eq!(EditorKeyBehavior::Ignore, ctrl(&mut ed, SYM_LEFT, 1));
    ed.shared.insert_grapheme("，");
    ed.shared.refresh_instant();
    let before = view(&ed);
    assert_eq!(EditorKeyBehavior::Absorb, ctrl(&mut ed, SYM_LEFT, 1));
    assert_eq!(before, view(&ed));

    let mut ed = instant_editor(CITY, &[]);
    type_keys(&mut ed, "s83ek4");
    ed.shared.insert_grapheme("，");
    ed.shared.refresh_instant();
    move_to(&mut ed, "哪個");
    press(&mut ed, SYM_RETURN);
    let before = view(&ed);
    assert_eq!("哪個，", before.preedit);
    for key in [SYM_LEFT, SYM_RIGHT] {
        assert_eq!(EditorKeyBehavior::Absorb, ctrl(&mut ed, key, 1));
        assert_eq!(before, view(&ed));
    }
}

#[test]
fn confirmed_words_are_not_edited() {
    let mut ed = city();
    move_to(&mut ed, "哪個");
    press(&mut ed, SYM_RETURN);
    ctrl(&mut ed, SYM_LEFT, 10);
    assert_eq!("【城】市造成", sentence(&ed));
}

#[test]
fn pending_syllable_can_be_edited() {
    let mut ed = instant_editor(CITY, &[]);
    type_keys(&mut ed, "s83ek4t/");
    ctrl(&mut ed, SYM_LEFT, 1);
    let shown = view(&ed);
    assert!(shown.items[0].starts_with("哪個【"), "{:?}", shown.items);
    assert!(shown.items[1..].contains(&"城".to_owned()));
    assert!(ed.entering_syllable());
}

/// 把往前第 `n` 個字開始的詞換成 `word`。
fn replace(ed: &mut Editor, n: usize, word: &str) {
    ctrl(ed, SYM_LEFT, n);
    move_to(ed, word);
    assert_eq!(EditorKeyBehavior::Absorb, press(ed, SYM_RETURN));
}

#[test]
fn replaces_city_with_program() {
    let mut ed = city();
    let before = preedit(&ed);
    replace(&mut ed, 4, "程式");
    let shown = view(&ed);
    assert_eq!("哪個程式造成", shown.items[0]);
    assert_eq!((0, 0), (shown.highlighted, shown.confirmed_len));
    assert_eq!(before, shown.preedit);
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("哪個程式造成", ed.display_commit());
}

#[test]
fn enter_on_the_sentence_changes_nothing() {
    let mut ed = city();
    let before = view(&ed);
    ctrl(&mut ed, SYM_LEFT, 4);
    press(&mut ed, SYM_HOME);
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_RETURN));
    assert_eq!(before, view(&ed));
}

#[test]
fn replaced_word_stays_while_typing() {
    let mut ed = city();
    replace(&mut ed, 4, "程式");
    type_keys(&mut ed, "g4");
    let text = sentence(&ed);
    // 最後一個詞可能還沒打完，後面的字可以改變它
    assert!(text.starts_with("哪個程式"), "{text}");
    assert_eq!(7, text.chars().count());
}

#[test]
fn replacing_from_inside_a_word_keeps_the_rest() {
    let mut ed = city();
    replace(&mut ed, 3, "是");
    assert_eq!("哪個城是造成", sentence(&ed));
}

#[test]
fn replaces_two_places() {
    let mut ed = city();
    replace(&mut ed, 4, "程式");
    replace(&mut ed, 2, "造");
    assert_eq!("哪個程式造成", sentence(&ed));
    replace(&mut ed, 4, "城市");
    assert_eq!("哪個城市造成", sentence(&ed));
}

#[test]
fn other_words_do_not_change() {
    let words = [CITY, &[("成事造", "ㄔㄥˊ ㄕˋ ㄗㄠˋ")]].concat();
    let mut ed = instant_editor(&words, &[("城市", "ㄔㄥˊ ㄕˋ")]);
    type_keys(&mut ed, "s83ek4t/6g4yl4t/6");
    replace(&mut ed, 4, "程式");
    assert!(sentence(&ed).starts_with("哪個程式"), "{}", sentence(&ed));
}

#[test]
fn replacing_pending_syllable_finishes_it() {
    let mut ed = instant_editor(CITY, &[]);
    type_keys(&mut ed, "s83ek4t/");
    replace(&mut ed, 1, "成");
    assert_eq!("哪個成", sentence(&ed));
    assert!(!ed.entering_syllable());
}

#[test]
fn unused_pending_syllable_can_continue() {
    let mut ed = instant_editor(CITY, &[("城市", "ㄔㄥˊ ㄕˋ")]);
    type_keys(&mut ed, "s83ek4t/6g4yl4t/");
    replace(&mut ed, 4, "程式");
    assert!(ed.entering_syllable());
    type_keys(&mut ed, "6");
    assert!(sentence(&ed).starts_with("哪個程式"), "{}", sentence(&ed));
    assert!(preedit(&ed).ends_with("ㄗㄠˋ ㄔㄥˊ"), "{}", preedit(&ed));
}

#[test]
fn backspace_after_replacing() {
    let mut ed = city();
    replace(&mut ed, 4, "程式");
    press(&mut ed, SYM_BACKSPACE);
    assert!(preedit(&ed).ends_with("ㄗㄠˋ ㄔㄥ"), "{}", preedit(&ed));
    assert!(sentence(&ed).starts_with("哪個程式"), "{}", sentence(&ed));
}

#[test]
fn replacing_does_not_learn() {
    let mut ed = city();
    replace(&mut ed, 4, "程式");
    press(&mut ed, SYM_RETURN);
    type_keys(&mut ed, "s83ek4t/6g4yl4t/6");
    assert_eq!("哪個城市造成", sentence(&ed));
}
