//! 即時候選模式中英混打的整合測試。

use super::{
    CharacterForm, Editor, EditorKeyBehavior, InstantView, LanguageMode,
    instant_tests::{
        add_phrase, highlight_text, instant_editor, move_to, preedit, press, type_keys, view,
    },
    zhuyin_layout::Ibm,
};
use crate::{
    input::{
        KeyboardEvent,
        keymap::{INVERTED_DVORAK_MAP, map_ascii},
        keysym::*,
    },
    user::ChosenWords,
};

/// 每個注音符號各一個字，讓每個按鍵都成立，與正式的詞典相同。
const SYMBOLS: &str = "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦ";

/// 可以輸入任何字母的編輯器，`words` 為另外加入的詞。
pub(super) fn english_editor(words: &[(&str, &str)], user_words: &[(&str, &str)]) -> Editor {
    let chars: Vec<_> =
        "八匹媽發搭他那拉哥科喝機七西知吃詩日資疵思衣屋迂啊喔鵝誒哀欸凹歐安恩骯鞥兒"
            .chars()
            .map(String::from)
            .collect();
    let symbols: Vec<_> = SYMBOLS.chars().map(String::from).collect();
    let singles = chars.iter().zip(&symbols).map(|(c, s)| (&**c, &**s));
    let entries: Vec<_> = words.iter().copied().chain(singles).collect();
    instant_editor(&entries, user_words)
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
    let mut ed = english_editor(&[], &[]);
    type_keys(&mut ed, "google");
    let shown = view(&ed);
    assert_eq!("Google", shown.items[0]);
    assert!(is_chinese(&shown.items[1]), "{:?}", shown.items);
    assert_eq!("Google", shown.preedit);
    assert_eq!(0, shown.confirmed_len);
}

#[test]
fn chinese_word_wins_over_english() {
    let mut ed = english_editor(&[("日子", "ㄖˋ ㄗ˙")], &[]);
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
    let mut ed = english_editor(words, &[]);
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
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "rup wu0 meetinge93fu6");
    let shown = view(&ed);
    assert_eq!("今天meeting改期", shown.items[0]);
    assert!(is_chinese(&shown.items[1]));
    assert_eq!("ㄐㄧㄣ ㄊㄧㄢmeetingㄍㄞˇ ㄑㄧˊ", shown.preedit);
}

#[test]
fn leading_word_is_offered_when_more_follows() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "google");
    assert_eq!(1, items(&ed).iter().filter(|it| *it == "Google").count());
    type_keys(&mut ed, "e93");
    assert_eq!("Google改", items(&ed)[0]);
    assert_eq!("Google", items(&ed)[2]);
}

#[test]
fn first_letter_absorbed_by_previous_syllable() {
    let mut ed = english_editor(SENTENCE, &[]);
    // j 與 i 原本會合成 ㄨㄛ
    type_keys(&mut ed, "jiphone");
    assert!(["我iPhone", "屋iPhone"].contains(&&*items(&ed)[0]));
    assert_eq!("ㄨiPhone", preedit(&ed));
}

#[test]
fn last_letter_absorbed_by_next_syllable() {
    let mut ed = english_editor(&[("公", "ㄍㄨㄥ"), ("翁", "ㄨㄥ")], &[]);
    // 最後的 e 原本會與後面合成 ㄍㄨㄥ
    type_keys(&mut ed, "googlej/");
    assert_eq!("Google翁", items(&ed)[0]);
    assert_eq!("Googleㄨㄥ", preedit(&ed));
}

#[test]
fn space_between_english_words_is_kept() {
    for keys in ["good morning", "good  morning", "good morning "] {
        let mut ed = english_editor(&[], &[]);
        type_keys(&mut ed, keys);
        assert_eq!("good morning", items(&ed)[0], "{keys}");
        assert_eq!("good morning", preedit(&ed), "{keys}");
    }
    let mut ed = english_editor(&[], &[]);
    type_keys(&mut ed, "good ");
    assert_eq!("good", items(&ed)[0]);
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "google ji3");
    assert_eq!("Google我", items(&ed)[0]);
}

#[test]
fn dvorak_uses_visible_letters() {
    let mut ed = english_editor(&[], &[]);
    for key in "google".bytes() {
        ed.process_keyevent(map_ascii(&INVERTED_DVORAK_MAP, key));
    }
    assert_eq!("Google", items(&ed)[0]);
}

#[test]
fn other_layouts_are_unchanged() {
    let mut ed = english_editor(&[], &[]);
    ed.set_syllable_editor(Box::new(Ibm::new()));
    type_keys(&mut ed, "google");
    assert!(items(&ed).iter().all(|it| is_chinese(it)));
}

#[test]
fn fullwidth_mode_outputs_fullwidth() {
    let mut ed = english_editor(&[], &[]);
    ed.set_editor_options(|opt| opt.character_form = CharacterForm::Fullwidth);
    type_keys(&mut ed, "google");
    assert_eq!("Ｇｏｏｇｌｅ", items(&ed)[0]);
}

#[test]
fn highlight_survives_space() {
    let mut ed = english_editor(&[("日子", "ㄖˋ ㄗ˙")], &[]);
    type_keys(&mut ed, "by");
    press(&mut ed, SYM_RIGHT);
    let before: InstantView = view(&ed);
    type_keys(&mut ed, " ");
    assert_eq!(before, view(&ed));
    assert_eq!("by", highlight_text(&ed));
}

#[test]
fn enter_commits_english() {
    let mut ed = english_editor(&[], &[]);
    type_keys(&mut ed, "google");
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("Google", ed.display_commit());
    assert!(ed.is_empty() && !ed.entering_syllable());
    assert_eq!("", preedit(&ed));
}

#[test]
fn leading_english_is_confirmed_then_rest_converts() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "googlee93fu6");
    assert_eq!("Google改期", items(&ed)[0]);
    move_to(&mut ed, "Google");
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_RETURN));
    let shown = view(&ed);
    assert_eq!("Googleㄍㄞˇ ㄑㄧˊ", shown.preedit);
    assert_eq!(6, shown.confirmed_len);
    assert_eq!("改期", shown.items[0]);
    press(&mut ed, SYM_RETURN);
    assert_eq!("Google改期", ed.display_commit());
}

#[test]
fn rest_stays_editable_after_confirming_english() {
    let mut ed = english_editor(SENTENCE, &[]);
    // 最後的 ㄍㄞ 還沒打完，確認前面之後要能繼續打聲調
    type_keys(&mut ed, "googlee9");
    move_to(&mut ed, "Google");
    press(&mut ed, SYM_RETURN);
    type_keys(&mut ed, "3");
    assert_eq!("Googleㄍㄞˇ", preedit(&ed));
    assert_eq!("改", items(&ed)[0]);
}

#[test]
fn second_english_word_is_found_after_confirming_the_first() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "google ji3meeting");
    assert_eq!("Google我meeting", items(&ed)[0]);
    move_to(&mut ed, "Google");
    press(&mut ed, SYM_RETURN);
    assert_eq!("Googleㄨㄛˇmeeting", preedit(&ed));
    assert_eq!("我meeting", items(&ed)[0]);
    press(&mut ed, SYM_RETURN);
    assert_eq!("Google我meeting", ed.display_commit());
}

#[test]
fn backspace_restores_confirmed_english() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "googlee93");
    move_to(&mut ed, "Google");
    press(&mut ed, SYM_RETURN);
    for _ in 0..3 {
        press(&mut ed, SYM_BACKSPACE);
    }
    assert_eq!(
        ("Google".into(), 6),
        (preedit(&ed), view(&ed).confirmed_len)
    );
    press(&mut ed, SYM_BACKSPACE);
    let shown = view(&ed);
    assert_eq!(("Google", 0), (&*shown.preedit, shown.confirmed_len));
    assert_eq!("Google", shown.items[0]);
    assert!(is_chinese(&shown.items[1]));
    press(&mut ed, SYM_BACKSPACE);
    type_keys(&mut ed, "e");
    assert_eq!("Google", items(&ed)[0]);
}

#[test]
fn backspace_reevaluates() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "ji3meetingx");
    press(&mut ed, SYM_BACKSPACE);
    assert!(items(&ed)[0].ends_with("meeting"));
    let mut ed = english_editor(&[], &[]);
    type_keys(&mut ed, "good ");
    for _ in 0.."good".len() {
        press(&mut ed, SYM_BACKSPACE);
    }
    assert_eq!("", preedit(&ed));
    // 刪掉的空白鍵不可影響後來的內容
    type_keys(&mut ed, "google");
    assert_eq!("Google", items(&ed)[0]);
}

#[test]
fn choosing_chinese_keeps_it() {
    let mut ed = english_editor(&[], &[]);
    type_keys(&mut ed, "google");
    press(&mut ed, SYM_RIGHT);
    let chosen = highlight_text(&ed);
    assert!(is_chinese(&chosen));
    press(&mut ed, SYM_RETURN);
    assert_eq!(chosen, ed.display_commit());
}

#[test]
fn interrupted_text_contains_english() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "rup wu0 meeting");
    assert_eq!(Some("今天meeting".to_owned()), ed.instant_final_text());
}

#[test]
fn long_input_with_english_is_confirmed() {
    let mut ed = english_editor(SENTENCE, &[]);
    ed.set_editor_options(|opt| opt.auto_commit_threshold = 100);
    type_keys(&mut ed, "google ");
    for _ in 0..40 {
        type_keys(&mut ed, "ji3");
    }
    type_keys(&mut ed, "meeting");
    assert!(view(&ed).confirmed_len > 0);
    press(&mut ed, SYM_RETURN);
    assert_eq!(
        format!("Google{}meeting", "我".repeat(40)),
        ed.display_commit()
    );
}

#[test]
fn add_phrase_with_english_is_refused() {
    let mut ed = english_editor(&[], &[]);
    type_keys(&mut ed, "google");
    assert_eq!(EditorKeyBehavior::Bell, add_phrase(&mut ed, 2));
    assert!(ed.notification().contains("加詞失敗"));
    assert_eq!("Google", items(&ed)[0]);
    assert_eq!(0, ed.user_dict().iter().count());
}

const SHIRT: &[(&str, &str)] = &[("需", "ㄒㄩ"), ("恤", "ㄒㄩˋ"), ("續", "ㄒㄩˋ")];

#[test]
fn capital_word_is_english() {
    let mut ed = english_editor(&[], &[]);
    for (keys, shown) in [("C", "C"), ("l", "Cl"), ("a", "Cla")] {
        assert_eq!(EditorKeyBehavior::Absorb, type_keys(&mut ed, keys));
        assert_eq!(shown, items(&ed)[0]);
    }
    type_keys(&mut ed, "ude");
    assert_eq!("Claude", items(&ed)[0]);
    assert_eq!("Claude", preedit(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("Claude", ed.display_commit());
    // 詞表沒有的字也可以
    type_keys(&mut ed, "Xqzrv");
    assert_eq!("Xqzrv", items(&ed)[0]);
}

#[test]
fn capital_before_chinese() {
    let mut ed = english_editor(SHIRT, &[]);
    type_keys(&mut ed, "Tvm");
    let shown = items(&ed);
    assert!(shown[0].starts_with('T') && shown[0].chars().count() == 2);
    assert_eq!("Tvm", shown[1]);
    move_to(&mut ed, "T恤");
    press(&mut ed, SYM_RETURN);
    assert_eq!("T恤", ed.display_commit());
    type_keys(&mut ed, "Tvm4");
    assert!(["T恤", "T續"].contains(&&*items(&ed)[0]));
    assert_eq!("Tㄒㄩˋ", preedit(&ed));
}

#[test]
fn word_after_capital_can_be_confirmed_first() {
    let words = [SHIRT, &[("衫", "ㄕㄢ")]].concat();
    let mut ed = english_editor(&words, &[]);
    type_keys(&mut ed, "Tvm4g0");
    move_to(&mut ed, "T恤");
    press(&mut ed, SYM_RETURN);
    assert_eq!("T恤ㄕㄢ", preedit(&ed));
    press(&mut ed, SYM_BACKSPACE);
    press(&mut ed, SYM_BACKSPACE);
    press(&mut ed, SYM_BACKSPACE);
    assert_eq!("Tㄒㄩˋ", preedit(&ed));
    assert_eq!(0, view(&ed).confirmed_len);
}

#[test]
fn capital_alone_commits_on_enter() {
    let mut ed = english_editor(&[], &[]);
    assert_eq!(EditorKeyBehavior::Absorb, type_keys(&mut ed, "A"));
    assert_eq!("A", preedit(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("A", ed.display_commit());
    type_keys(&mut ed, "A");
    press(&mut ed, SYM_BACKSPACE);
    assert_eq!("", preedit(&ed));
}

#[test]
fn capital_after_chinese() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "ji3Claude");
    assert_eq!("我Claude", items(&ed)[0]);
    type_keys(&mut ed, " e93");
    assert_eq!("我Claude改", items(&ed)[0]);
}

#[test]
fn english_mode_is_unchanged() {
    let mut ed = english_editor(&[], &[]);
    ed.set_editor_options(|opt| opt.language_mode = LanguageMode::English);
    assert_eq!(EditorKeyBehavior::Commit, type_keys(&mut ed, "A"));
    assert_eq!("A", ed.display_commit());
}

#[test]
fn easy_symbols_still_work() {
    let mut ed = english_editor(&[], &[]);
    ed.set_editor_options(|opt| opt.easy_symbol_input = true);
    assert!(!ed.accepts_english_letters());
    assert_eq!(EditorKeyBehavior::Commit, type_keys(&mut ed, "A"));
}

#[test]
fn control_letter_is_not_english() {
    let mut ed = english_editor(&[], &[]);
    let mut event = map_ascii(&INVERTED_DVORAK_MAP, b'A');
    event.state |= KeyboardEvent::builder().control().build().state;
    ed.process_keyevent(event);
    assert_eq!("", preedit(&ed));
}

#[test]
fn syllables_untouched_by_english_stay_the_same() {
    let mut ed = english_editor(&[("人", "ㄖㄣˊ")], &[]);
    // 切換中英文會結束音節，之後的 ㄣ 是另一個音節
    type_keys(&mut ed, "b");
    for mode in [LanguageMode::English, LanguageMode::Chinese] {
        ed.set_editor_options(|opt| opt.language_mode = mode);
    }
    type_keys(&mut ed, "p meeting");
    assert_eq!("ㄖ ㄣmeeting", preedit(&ed));
}

const DAYS: &[(&str, &str)] = &[("日子", "ㄖˋ ㄗ˙")];

/// 選取候選並送出。
fn commit(ed: &mut Editor, keys: &str, text: &str) {
    type_keys(ed, keys);
    move_to(ed, text);
    assert_eq!(EditorKeyBehavior::Commit, press(ed, SYM_RETURN));
    assert_eq!(text, ed.display_commit());
}

/// 輸入後第一個候選，並清空組字區。
fn first(ed: &mut Editor, keys: &str) -> String {
    type_keys(ed, keys);
    let first = items(ed)[0].clone();
    press(ed, SYM_ESC);
    first
}

#[test]
fn choosing_second_makes_it_first_until_chinese_is_chosen() {
    let mut ed = english_editor(DAYS, &[]);
    assert_eq!("日子", first(&mut ed, "by"));
    commit(&mut ed, "by", "by");
    assert_eq!("by", first(&mut ed, "by"));
    commit(&mut ed, "by", "日子");
    assert_eq!("日子", first(&mut ed, "by"));
}

#[test]
fn unknown_word_is_remembered() {
    let mut ed = english_editor(SENTENCE, &[]);
    commit(&mut ed, "gqzrv", "gqzrv");
    assert_eq!("gqzrv", first(&mut ed, "gqzrv"));
    assert_eq!("我gqzrv改", first(&mut ed, "ji3gqzrve93"));
}

#[test]
fn chosen_words_are_kept_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("english_words.txt");
    let open = || {
        let mut ed = english_editor(DAYS, &[]);
        ed.shared.chosen_words = ChosenWords::open(Some(path.clone()));
        ed
    };
    let (mut ed, mut other) = (open(), open());
    // 直接接受第一個候選，或只是逐詞確認，都不需要記錄
    commit(&mut ed, "google", "Google");
    commit(&mut ed, "Claude", "Claude");
    type_keys(&mut ed, "googlee");
    move_to(&mut ed, "Google");
    press(&mut ed, SYM_RETURN);
    press(&mut ed, SYM_ESC);
    assert!(!path.exists());
    commit(&mut ed, "by", "by");
    assert_eq!("by\n", std::fs::read_to_string(&path).unwrap());
    // 另一個程式下次開始輸入時就會知道
    assert_eq!("by", first(&mut other, "by"));
}

#[test]
fn learning_can_be_disabled() {
    for history in [true, false] {
        let mut ed = english_editor(DAYS, &[]);
        ed.shared.chosen_words.add("gqzrv");
        ed.set_editor_options(|opt| {
            opt.auto_learn_user_history = history;
            opt.disable_auto_learn_phrase = history;
        });
        commit(&mut ed, "by", "by");
        assert_eq!("日子", first(&mut ed, "by"));
        // 已經記住的仍然有效
        assert_eq!("gqzrv", first(&mut ed, "gqzrv"));
    }
}

#[test]
fn english_inside_a_chinese_word_is_ignored() {
    let words = [
        SENTENCE,
        &[("較高", "ㄐㄧㄠˋ ㄍㄠ"), ("較", "ㄐㄧㄠˋ"), ("高", "ㄍㄠ")],
    ]
    .concat();
    let mut ed = english_editor(&words, &[]);
    // 較高的按鍵是 rulel，裡面有 rule
    type_keys(&mut ed, "rulel");
    assert_eq!("較高", items(&ed)[0]);
    press(&mut ed, SYM_ESC);
    type_keys(&mut ed, "ji3rulele93");
    assert_eq!("我較高改", items(&ed)[0]);
    press(&mut ed, SYM_ESC);
    // 選過的字與比中文詞更長的英文字仍然優先
    ed.shared.chosen_words.add("rule");
    assert!(first(&mut ed, "ji3rulel").starts_with("我rule"));
}

/// 這些英文字的按鍵剛好都是一個中文詞。
pub(super) const COMMON: &[(&str, &str)] = &[
    ("賊眼", "ㄗㄟˊ ㄧㄢˇ"),
    ("賊", "ㄗㄟˊ"),
    ("錯過", "ㄘㄨㄛˋ ㄍㄨㄛˋ"),
    ("內", "ㄋㄟˋ"),
    ("美元", "ㄇㄟˇ ㄩㄢˊ"),
    ("墨西哥", "ㄇㄛˋ ㄒㄧ ㄍㄜ"),
];

#[test]
fn english_sentence_keeps_short_words() {
    let words = [SENTENCE, COMMON].concat();
    for keys in [
        "how are you",
        "thank you",
        "he is so good",
        "I love you",
        "A good day",
        "I am",
    ] {
        let mut ed = english_editor(&words, &[]);
        type_keys(&mut ed, keys);
        assert_eq!(keys, items(&ed)[0]);
        assert_eq!(keys, preedit(&ed));
        press(&mut ed, SYM_RETURN);
        assert_eq!(keys, ed.display_commit());
    }
    // 單獨出現時仍然以中文為主，但選得到英文
    let mut ed = english_editor(&words, &[]);
    type_keys(&mut ed, "you");
    assert_eq!(["賊眼", "you"], items(&ed)[..2]);
    press(&mut ed, SYM_ESC);
    type_keys(&mut ed, "ji3 you");
    assert_eq!(["我賊眼", "我you"], items(&ed)[..2]);
    // 字母後面的中文不受影響
    press(&mut ed, SYM_ESC);
    type_keys(&mut ed, "A e93");
    assert_eq!("A改", items(&ed)[0]);
}

#[test]
fn space_stays_when_words_are_confirmed_one_by_one() {
    let words = [SENTENCE, COMMON].concat();
    let mut ed = english_editor(&words, &[]);
    type_keys(&mut ed, "how are you");
    for (word, shown) in [("how", "how are you"), (" are", "how are you")] {
        move_to(&mut ed, word);
        assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_RETURN));
        assert_eq!(shown, preedit(&ed));
    }
    press(&mut ed, SYM_RETURN);
    assert_eq!("how are you", ed.display_commit());
    // 復原之後再確認，空格也還在
    type_keys(&mut ed, "good morning");
    move_to(&mut ed, "good");
    press(&mut ed, SYM_RETURN);
    for _ in 0.."morning".len() {
        press(&mut ed, SYM_BACKSPACE);
    }
    assert_eq!("good", preedit(&ed));
    type_keys(&mut ed, "google");
    assert_eq!("good Google", preedit(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("good Google", ed.display_commit());
    // 英文後面接中文時沒有空格
    type_keys(&mut ed, "good ji3");
    move_to(&mut ed, "good");
    press(&mut ed, SYM_RETURN);
    press(&mut ed, SYM_RETURN);
    assert_eq!("good我", ed.display_commit());
}

#[test]
fn capital_name_is_english_unless_bopomofo_is_complete() {
    let words = [SENTENCE, COMMON, SHIRT].concat();
    let mut ed = english_editor(&words, &[]);
    // ave 是 ㄇㄒㄍ，剛好對到墨西哥，但都只有聲母
    type_keys(&mut ed, "Dave");
    assert_eq!("Dave", items(&ed)[0]);
    press(&mut ed, SYM_ESC);
    type_keys(&mut ed, "Tvm");
    assert_eq!("Tvm", items(&ed)[1]);
}

#[test]
fn choosing_english_in_a_sentence_is_remembered() {
    let words = [SENTENCE, COMMON].concat();
    let mut ed = english_editor(&words, &[]);
    commit(&mut ed, "ji3 you", "我you");
    assert_eq!("我you", first(&mut ed, "ji3 you"));
    assert_eq!("you", first(&mut ed, "you"));
}

#[test]
fn long_english_sentence_stays_english() {
    let more = &[
        ("一年", "ㄧ ㄋㄧㄢˊ"),
        ("誰", "ㄕㄟˊ"),
        ("美術館", "ㄇㄟˇ ㄕㄨˋ ㄍㄨㄢˇ"),
    ];
    let words = [SENTENCE, COMMON, more].concat();
    let mut ed = english_editor(&words, &[]);
    // 超過 30 個音節，前面的字會自動確認
    let keys = "let us go to the office at your age and have a meeting with us";
    type_keys(&mut ed, keys);
    assert!(view(&ed).confirmed_len > 0);
    assert_eq!(keys, preedit(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!(keys, ed.display_commit());
}

#[test]
fn lone_a_and_i_follow_their_neighbors() {
    let words = [SENTENCE, COMMON].concat();
    for (keys, shown) in [
        ("have a meeting", "have a meeting"),
        ("i love you", "i love you"),
        ("google a", "Google a"),
    ] {
        let mut ed = english_editor(&words, &[]);
        type_keys(&mut ed, keys);
        assert_eq!(shown, items(&ed)[0]);
    }
    let mut ed = english_editor(&words, &[]);
    type_keys(&mut ed, "a ji3");
    assert!(is_chinese(&items(&ed)[0]));
}

#[test]
fn space_typed_in_english_mode_is_kept() {
    let mut ed = english_editor(SENTENCE, &[]);
    let set = |ed: &mut Editor, mode| ed.set_editor_options(|opt| opt.language_mode = mode);
    // 空白鍵結束音節之後，在同一個位置以英文模式輸入空格
    type_keys(&mut ed, "ji3 ");
    set(&mut ed, LanguageMode::English);
    type_keys(&mut ed, " ");
    set(&mut ed, LanguageMode::Chinese);
    type_keys(&mut ed, "google");
    assert_eq!("我 Google", items(&ed)[0]);
    press(&mut ed, SYM_RETURN);
    assert_eq!("我 Google", ed.display_commit());
}

#[test]
fn canonical_spelling_when_typed_in_lowercase() {
    let mut ed = english_editor(&[], &[]);
    type_keys(&mut ed, "iphone");
    assert_eq!("iPhone", items(&ed)[0]);
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("iPhone", ed.display_commit());
}

#[test]
fn typed_capitals_are_kept() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "IPhone");
    assert_eq!("IPhone", items(&ed)[0]);
    press(&mut ed, SYM_ESC);
    // 確認之後再輸入，仍照原樣
    type_keys(&mut ed, "Iphonee93");
    assert_eq!("Iphone改", items(&ed)[0]);
    move_to(&mut ed, "Iphone");
    press(&mut ed, SYM_RETURN);
    assert_eq!("Iphoneㄍㄞˇ", preedit(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("Iphone改", ed.display_commit());
}

#[test]
fn canonical_spelling_in_fullwidth() {
    let mut ed = english_editor(&[], &[]);
    ed.set_editor_options(|opt| opt.character_form = CharacterForm::Fullwidth);
    type_keys(&mut ed, "iphone");
    assert_eq!("ｉＰｈｏｎｅ", items(&ed)[0]);
}

#[test]
fn canonical_spelling_survives_confirming() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "iphonee93");
    assert_eq!("iPhone改", items(&ed)[0]);
    move_to(&mut ed, "iPhone");
    press(&mut ed, SYM_RETURN);
    assert_eq!("iPhoneㄍㄞˇ", preedit(&ed));
    assert_eq!("改", items(&ed)[0]);
    // 復原成按鍵後仍是同一個字，沒有遺失按鍵
    for _ in 0..3 {
        press(&mut ed, SYM_BACKSPACE);
    }
    assert_eq!(
        ("iPhone".into(), 6),
        (preedit(&ed), view(&ed).confirmed_len)
    );
    press(&mut ed, SYM_BACKSPACE);
    let shown = view(&ed);
    assert_eq!(("iPhone", 0), (&*shown.preedit, shown.confirmed_len));
    assert_eq!("iPhone", shown.items[0]);
    press(&mut ed, SYM_BACKSPACE);
    type_keys(&mut ed, "e");
    assert_eq!("iPhone", items(&ed)[0]);
    press(&mut ed, SYM_ESC);
    // 後面接著英文字
    type_keys(&mut ed, "youtube meeting");
    move_to(&mut ed, "YouTube");
    press(&mut ed, SYM_RETURN);
    assert_eq!("YouTube meeting", preedit(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("YouTube meeting", ed.display_commit());
}

#[test]
fn proper_nouns_are_english() {
    let names = [
        "Taiwan", "Japan", "America", "Monday", "January", "Taipei", "Tokyo", "English",
    ];
    for name in names {
        let mut ed = english_editor(&[], &[]);
        type_keys(&mut ed, &name.to_ascii_lowercase());
        assert_eq!(name, items(&ed)[0]);
    }
}

#[test]
fn proper_noun_in_sentence() {
    let words = [SENTENCE, COMMON].concat();
    let mut ed = english_editor(&words, &[]);
    type_keys(&mut ed, "i love taiwan");
    assert_eq!("i love Taiwan", items(&ed)[0]);
}

#[test]
fn common_words_stay_lowercase() {
    for word in [
        "march", "may", "august", "china", "turkey", "polish", "french",
    ] {
        assert_eq!(Some(word), super::english::canonical(word));
    }
}

#[test]
fn shift_typed_word_keeps_its_capital_after_backspace() {
    let mut ed = english_editor(SENTENCE, &[]);
    // 按 Shift 打的 Google 與詞表寫法相同，退回字中仍是大寫開頭的英文
    type_keys(&mut ed, "Googlee93");
    move_to(&mut ed, "Google");
    press(&mut ed, SYM_RETURN);
    assert_eq!("Googleㄍㄞˇ", preedit(&ed));
    for _ in 0..6 {
        press(&mut ed, SYM_BACKSPACE);
    }
    assert_eq!("Goog", preedit(&ed));
    assert_eq!("Goog", items(&ed)[0]);
}

#[test]
fn proper_noun_between_chinese_words() {
    let mut ed = english_editor(SENTENCE, &[]);
    type_keys(&mut ed, "ji3taiwane93");
    assert_eq!("我Taiwan改", items(&ed)[0]);
    move_to(&mut ed, "我Taiwan改");
    press(&mut ed, SYM_RETURN);
    assert_eq!("我Taiwan改", ed.display_commit());
}

#[test]
fn raw_zhuyin_keeps_chosen_english() {
    let mut ed = english_editor(&[("出席", "ㄔㄨ ㄒㄧˊ")], &[]);
    commit(&mut ed, "tv", "TV");
    type_keys(&mut ed, "tv");
    assert_eq!("TV", items(&ed)[0]);
    ed.shared.instant.highlight = ed.shared.instant.entries.len() - 1;
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("ㄔㄒ", ed.display_commit());
    assert!(ed.shared.chosen_words.contains("tv"));
}

#[test]
fn chosen_word_keeps_its_usual_spelling() {
    let mut ed = english_editor(&[("出席", "ㄔㄨ ㄒㄧˊ")], &[]);
    assert_eq!("出席", first(&mut ed, "tv"));
    commit(&mut ed, "tv", "TV");
    assert!(ed.shared.chosen_words.contains("tv"));
    assert_eq!("TV", first(&mut ed, "tv"));
    // 改選中文之後就忘記
    commit(&mut ed, "tv", "出席");
    assert!(!ed.shared.chosen_words.contains("tv"));
    assert_eq!("出席", first(&mut ed, "tv"));
}
