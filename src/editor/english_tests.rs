//! 即時候選模式中英混打的整合測試。

use super::{
    CharacterForm, ConversionEngineKind, Editor, EditorKeyBehavior, InstantView,
    instant_tests::{
        add_phrase, highlight_text, instant_editor, move_to, preedit, press, type_keys, view,
    },
    zhuyin_layout::Ibm,
};
use crate::{
    conversion::remote::testing::FakeConverter,
    input::{
        keymap::{INVERTED_DVORAK_MAP, map_ascii},
        keysym::*,
    },
};

/// 每個注音符號各一個字，讓每個按鍵都成立，與正式的詞典相同。
const SYMBOLS: &str = "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦ";

/// 可以輸入任何字母的編輯器，`words` 為另外加入的詞。
pub(super) fn english_editor(words: &[(&str, &str)]) -> Editor {
    let chars: Vec<_> =
        "八匹媽發搭他那拉哥科喝機七西知吃詩日資疵思衣屋迂啊喔鵝誒哀欸凹歐安恩骯鞥兒"
            .chars()
            .map(String::from)
            .collect();
    let symbols: Vec<_> = SYMBOLS.chars().map(String::from).collect();
    let singles = chars.iter().zip(&symbols).map(|(c, s)| (&**c, &**s));
    let entries: Vec<_> = words.iter().copied().chain(singles).collect();
    instant_editor(&entries, &[])
}

pub(super) const SENTENCE: &[(&str, &str)] = &[
    ("今天", "ㄐㄧㄣ ㄊㄧㄢ"),
    ("改期", "ㄍㄞˇ ㄑㄧˊ"),
    ("今", "ㄐㄧㄣ"),
    ("天", "ㄊㄧㄢ"),
    ("改", "ㄍㄞˇ"),
    ("期", "ㄑㄧˊ"),
    ("我", "ㄨㄛˇ"),
];

fn items(ed: &Editor) -> Vec<String> {
    view(ed).items
}

fn is_chinese(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| !ch.is_ascii())
}

#[test]
fn known_word_is_first() {
    let mut ed = english_editor(&[]);
    type_keys(&mut ed, "google");
    let shown = view(&ed);
    assert_eq!("google", shown.items[0]);
    assert!(is_chinese(&shown.items[1]), "{:?}", shown.items);
    assert_eq!("google", shown.preedit);
    assert_eq!(0, shown.confirmed_len);
}

#[test]
fn chinese_word_wins_over_english() {
    let mut ed = english_editor(&[("日子", "ㄖˋ ㄗ˙")]);
    type_keys(&mut ed, "by");
    assert_eq!(["日子", "by"], items(&ed)[..2]);
    assert_eq!("ㄖ ㄗ", preedit(&ed));
}

#[test]
fn unknown_word_is_last_on_first_page() {
    let options = |ed: &mut Editor| ed.set_editor_options(|opt| opt.candidates_per_page = 3);
    // 多一些開頭的詞，讓候選超過一頁
    let words = &[
        ("屬", "ㄕㄨˇ"),
        ("說", "ㄕㄨㄛ"),
        ("失", "ㄕ"),
        ("師", "ㄕ"),
        ("獅", "ㄕ"),
    ];
    let mut ed = english_editor(words);
    options(&mut ed);
    type_keys(&mut ed, "gqzrv");
    let shown = items(&ed);
    assert_eq!(4, shown.len());
    assert_eq!("gqzrv", shown[3]);
    assert!(shown[..3].iter().all(|it| is_chinese(it)), "{shown:?}");
    // 其他候選只是往後移，沒有消失
    press(&mut ed, SYM_PAGEDOWN);
    assert!(items(&ed).iter().all(|it| is_chinese(it)));
}

#[test]
fn english_inside_a_sentence() {
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "rup wu0 meetinge93fu6");
    let shown = view(&ed);
    assert_eq!("今天meeting改期", shown.items[0]);
    assert!(is_chinese(&shown.items[1]));
    assert_eq!("ㄐㄧㄣ ㄊㄧㄢmeetingㄍㄞˇ ㄑㄧˊ", shown.preedit);
}

#[test]
fn leading_word_is_offered_when_more_follows() {
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "google");
    assert_eq!(1, items(&ed).iter().filter(|it| *it == "google").count());
    type_keys(&mut ed, "e93");
    assert_eq!("google改", items(&ed)[0]);
    assert_eq!("google", items(&ed)[2]);
}

#[test]
fn first_letter_absorbed_by_previous_syllable() {
    let mut ed = english_editor(SENTENCE);
    // j 與 i 原本會合成 ㄨㄛ
    type_keys(&mut ed, "jiphone");
    assert!(["我iphone", "屋iphone"].contains(&&*items(&ed)[0]));
    assert_eq!("ㄨiphone", preedit(&ed));
}

#[test]
fn last_letter_absorbed_by_next_syllable() {
    let mut ed = english_editor(&[("公", "ㄍㄨㄥ"), ("翁", "ㄨㄥ")]);
    // 最後的 e 原本會與後面合成 ㄍㄨㄥ
    type_keys(&mut ed, "googlej/");
    assert_eq!("google翁", items(&ed)[0]);
    assert_eq!("googleㄨㄥ", preedit(&ed));
}

#[test]
fn space_between_english_words_is_kept() {
    for keys in ["good morning", "good  morning", "good morning "] {
        let mut ed = english_editor(&[]);
        type_keys(&mut ed, keys);
        assert_eq!("good morning", items(&ed)[0], "{keys}");
        assert_eq!("good morning", preedit(&ed), "{keys}");
    }
    let mut ed = english_editor(&[]);
    type_keys(&mut ed, "good ");
    assert_eq!("good", items(&ed)[0]);
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "google ji3");
    assert_eq!("google我", items(&ed)[0]);
}

#[test]
fn dvorak_uses_visible_letters() {
    let mut ed = english_editor(&[]);
    for key in "google".bytes() {
        ed.process_keyevent(map_ascii(&INVERTED_DVORAK_MAP, key));
    }
    assert_eq!("google", items(&ed)[0]);
}

#[test]
fn other_layouts_are_unchanged() {
    let mut ed = english_editor(&[]);
    ed.set_syllable_editor(Box::new(Ibm::new()));
    type_keys(&mut ed, "google");
    assert!(items(&ed).iter().all(|it| is_chinese(it)));
}

#[test]
fn fullwidth_mode_outputs_fullwidth() {
    let mut ed = english_editor(&[]);
    ed.set_editor_options(|opt| opt.character_form = CharacterForm::Fullwidth);
    type_keys(&mut ed, "google");
    assert_eq!("ｇｏｏｇｌｅ", items(&ed)[0]);
}

#[test]
fn highlight_survives_space() {
    let mut ed = english_editor(&[("日子", "ㄖˋ ㄗ˙")]);
    type_keys(&mut ed, "by");
    press(&mut ed, SYM_RIGHT);
    let before: InstantView = view(&ed);
    type_keys(&mut ed, " ");
    assert_eq!(before, view(&ed));
    assert_eq!("by", highlight_text(&ed));
}

#[test]
fn enter_commits_english() {
    let mut ed = english_editor(&[]);
    type_keys(&mut ed, "google");
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("google", ed.display_commit());
    assert!(ed.is_empty() && !ed.entering_syllable());
    assert_eq!("", preedit(&ed));
}

#[test]
fn leading_english_is_confirmed_then_rest_converts() {
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "googlee93fu6");
    assert_eq!("google改期", items(&ed)[0]);
    move_to(&mut ed, "google");
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_RETURN));
    let shown = view(&ed);
    assert_eq!("googleㄍㄞˇ ㄑㄧˊ", shown.preedit);
    assert_eq!(6, shown.confirmed_len);
    assert_eq!("改期", shown.items[0]);
    press(&mut ed, SYM_RETURN);
    assert_eq!("google改期", ed.display_commit());
}

#[test]
fn rest_stays_editable_after_confirming_english() {
    let mut ed = english_editor(SENTENCE);
    // 最後的 ㄍㄞ 還沒打完，確認前面之後要能繼續打聲調
    type_keys(&mut ed, "googlee9");
    move_to(&mut ed, "google");
    press(&mut ed, SYM_RETURN);
    type_keys(&mut ed, "3");
    assert_eq!("googleㄍㄞˇ", preedit(&ed));
    assert_eq!("改", items(&ed)[0]);
}

#[test]
fn second_english_word_is_found_after_confirming_the_first() {
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "google ji3meeting");
    assert_eq!("google我meeting", items(&ed)[0]);
    move_to(&mut ed, "google");
    press(&mut ed, SYM_RETURN);
    assert_eq!("googleㄨㄛˇmeeting", preedit(&ed));
    assert_eq!("我meeting", items(&ed)[0]);
    press(&mut ed, SYM_RETURN);
    assert_eq!("google我meeting", ed.display_commit());
}

#[test]
fn backspace_restores_confirmed_english() {
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "googlee93");
    move_to(&mut ed, "google");
    press(&mut ed, SYM_RETURN);
    for _ in 0..3 {
        press(&mut ed, SYM_BACKSPACE);
    }
    assert_eq!(
        ("google".into(), 6),
        (preedit(&ed), view(&ed).confirmed_len)
    );
    press(&mut ed, SYM_BACKSPACE);
    let shown = view(&ed);
    assert_eq!(("google", 0), (&*shown.preedit, shown.confirmed_len));
    assert_eq!("google", shown.items[0]);
    assert!(is_chinese(&shown.items[1]));
    press(&mut ed, SYM_BACKSPACE);
    type_keys(&mut ed, "e");
    assert_eq!("google", items(&ed)[0]);
}

#[test]
fn backspace_reevaluates() {
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "ji3meetingx");
    press(&mut ed, SYM_BACKSPACE);
    assert!(items(&ed)[0].ends_with("meeting"));
    let mut ed = english_editor(&[]);
    type_keys(&mut ed, "good ");
    for _ in 0.."good".len() {
        press(&mut ed, SYM_BACKSPACE);
    }
    assert_eq!("", preedit(&ed));
    // 刪掉的空白鍵不可影響後來的內容
    type_keys(&mut ed, "google");
    assert_eq!("google", items(&ed)[0]);
}

#[test]
fn choosing_chinese_keeps_it() {
    let mut ed = english_editor(&[]);
    type_keys(&mut ed, "google");
    press(&mut ed, SYM_RIGHT);
    let chosen = highlight_text(&ed);
    assert!(is_chinese(&chosen));
    press(&mut ed, SYM_RETURN);
    assert_eq!(chosen, ed.display_commit());
}

#[test]
fn interrupted_text_contains_english() {
    let mut ed = english_editor(SENTENCE);
    type_keys(&mut ed, "rup wu0 meeting");
    assert_eq!(Some("今天meeting".to_owned()), ed.instant_final_text());
}

#[test]
fn long_input_with_english_is_confirmed() {
    let mut ed = english_editor(SENTENCE);
    ed.set_editor_options(|opt| opt.auto_commit_threshold = 100);
    type_keys(&mut ed, "google ");
    for _ in 0..40 {
        type_keys(&mut ed, "ji3");
    }
    type_keys(&mut ed, "meeting");
    assert!(view(&ed).confirmed_len > 0);
    press(&mut ed, SYM_RETURN);
    assert_eq!(
        format!("google{}meeting", "我".repeat(40)),
        ed.display_commit()
    );
}

#[test]
fn add_phrase_with_english_is_refused() {
    let mut ed = english_editor(&[]);
    type_keys(&mut ed, "google");
    assert_eq!(EditorKeyBehavior::Bell, add_phrase(&mut ed, 2));
    assert!(ed.notification().contains("加詞失敗"));
    assert_eq!("google", items(&ed)[0]);
    assert_eq!(0, ed.user_dict().iter().count());
}

#[test]
fn english_is_not_sent_to_remote() {
    let mut ed = english_editor(SENTENCE);
    ed.set_editor_options(|opt| opt.conversion_engine = ConversionEngineKind::GoogleEngine);
    let fake = FakeConverter::default();
    ed.set_remote_converter(fake.boxed());
    type_keys(&mut ed, "ji3 meet");
    assert_eq!("我meet", items(&ed)[0]);
    fake.take_sent();
    type_keys(&mut ed, "ing");
    assert_eq!("我meeting", items(&ed)[0]);
    assert_eq!(0, fake.take_sent().len());
}
