//! 即時候選模式的整合測試。

use super::{
    ConversionEngineKind, Editor, EditorBuilder, EditorKeyBehavior, InstantView, LanguageMode,
    SymbolSelector, UserPhraseAddDirection,
    english_tests::english_editor,
    instant::Confirmed,
    testing::{Lcg, syllables, words},
    zhuyin_layout::Hsu,
};
use crate::{
    conversion::{Selection, SelectionKind, Symbol},
    dictionary::LookupStrategy,
    input::{
        KeyboardEvent,
        keymap::{INVERTED_DVORAK_MAP, KEYPAD_MAP, QWERTY_MAP, map_ascii},
        keysym::*,
    },
    user::UserDict,
};

/// 開啟即時候選的編輯器；`user_words` 為自訂詞（詞, 注音）。
pub(super) fn instant_editor(entries: &[(&str, &str)], user_words: &[(&str, &str)]) -> Editor {
    let (mut string_table, static_dict) = words(entries);
    let mut user_dict = UserDict::new();
    for (word, zhuyin) in user_words {
        user_dict.insert(&syllables(zhuyin), string_table.intern(word));
    }
    let mut editor = EditorBuilder::new()
        .string_table(string_table)
        .static_dict(static_dict)
        .user_dict(user_dict)
        .symbol_selector(SymbolSelector::new("…\n※\n".as_bytes()).unwrap())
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

/// 每個候選涵蓋的起點與終點，不含注音原文。
fn spans(ed: &Editor) -> Vec<(usize, usize)> {
    let entries = &ed.shared.instant.entries;
    entries
        .iter()
        .filter(|e| !e.raw_zhuyin)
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

/// 自訂詞的分數比較高，用來模擬比較常用的詞。
fn first_with_common_word(
    entries: &[(&str, &str)],
    common: (&str, &str),
    completed: &str,
    pending: &str,
) -> String {
    let mut ed = instant_editor(entries, &[common]);
    fill(&mut ed, completed, pending);
    texts(&ed)[0].to_owned()
}

#[test]
fn complete_word_comes_before_longer_reading() {
    let entries = [
        ("分析", "ㄈㄣ ㄒㄧ"),
        ("分", "ㄈㄣ"),
        ("西", "ㄒㄧ"),
        ("享", "ㄒㄧㄤˇ"),
    ];
    let mut ed = instant_editor(&entries, &[("分享", "ㄈㄣ ㄒㄧㄤˇ")]);
    type_keys(&mut ed, "zpvu");
    assert_eq!("分析", texts(&ed)[0]);
    assert_eq!("分享", texts(&ed)[1], "還沒打完的詞仍然列出");
    type_keys(&mut ed, ";");
    assert_eq!("分享", texts(&ed)[0]);
}

#[test]
fn complete_character_comes_before_longer_reading() {
    let mut ed = instant_editor(&[("西", "ㄒㄧ")], &[("想", "ㄒㄧㄤˇ")]);
    fill(&mut ed, "", "ㄒㄧ");
    assert_eq!(vec!["西", "想", "ㄒㄧ"], texts(&ed));
}

#[test]
fn omitted_tone_is_still_complete() {
    let entries = [("洗", "ㄒㄧˇ")];
    let first = |typed| first_with_common_word(&entries, ("想", "ㄒㄧㄤˇ"), "", typed);
    assert_eq!("洗", first("ㄒㄧ"));
    // 已經打了聲調就要相同
    let entries = [("西", "ㄒㄧ"), ("細", "ㄒㄧˋ")];
    let ed = &mut instant_editor(&entries, &[]);
    fill(ed, "ㄒㄧˋ", "");
    assert_eq!(vec!["細", "ㄒㄧˋ"], texts(ed));
}

#[test]
fn single_symbol_syllable_completes_word() {
    let entries = [("考試", "ㄎㄠˇ ㄕˋ"), ("試", "ㄕˋ")];
    let common = ("考上", "ㄎㄠˇ ㄕㄤˋ");
    let first = first_with_common_word(&entries, common, "ㄎㄠ", "ㄕ");
    assert_eq!("考試", first);
}

#[test]
fn single_symbols_do_not_prefer_complete_word() {
    // 每個音節只打一個符號時，無法分辨 ㄕ、ㄧ 是縮寫還是完整的音節
    let entries = [("時日", "ㄕˊ ㄖˋ"), ("日", "ㄖˋ")];
    let first = first_with_common_word(&entries, ("生日", "ㄕㄥ ㄖˋ"), "ㄕ", "ㄖ");
    assert_eq!("生日", first);
    let entries = [("一時", "ㄧ ㄕˊ"), ("時", "ㄕˊ")];
    let first = first_with_common_word(&entries, ("醫生", "ㄧ ㄕㄥ"), "ㄧ", "ㄕ");
    assert_eq!("醫生", first);
}

#[test]
fn incomplete_word_is_predicted_without_complete_one() {
    let entries = [("今", "ㄐㄧㄣ"), ("提", "ㄊㄧˊ")];
    let first = first_with_common_word(&entries, ("今天", "ㄐㄧㄣ ㄊㄧㄢ"), "ㄐㄧㄣ", "ㄊㄧ");
    assert_eq!("今天", first);
}

#[test]
fn uncommon_complete_word_is_not_preferred() {
    let mut ed = instant_editor(&[("西", "ㄒㄧ")], &[("分享", "ㄈㄣ ㄒㄧㄤˇ")]);
    let rare = ed.shared.string_table.intern("氛息");
    let reading = syllables("ㄈㄣ ㄒㄧ");
    let dict = &mut ed.shared.dict.user_dict;
    dict.insert_with_pref(&reading, rare, UserDict::MIN + 1);
    fill(&mut ed, "ㄈㄣ", "ㄒㄧ");
    assert_eq!("分享", texts(&ed)[0]);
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
    assert_eq!(vec!["人", "ㄖ"], texts(&ed));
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
pub(super) fn type_keys(ed: &mut Editor, keys: &str) -> EditorKeyBehavior {
    for key in keys.bytes() {
        ed.process_keyevent(map_ascii(&QWERTY_MAP, key));
    }
    ed.last_key_behavior()
}

/// 按下不會產生文字的鍵。
pub(super) fn press(ed: &mut Editor, ksym: Keysym) -> EditorKeyBehavior {
    ed.process_keyevent(KeyboardEvent::builder().ksym(ksym).build())
}

pub(super) fn view(ed: &Editor) -> InstantView {
    ed.instant_view().expect("即時候選應該有作用")
}

pub(super) fn preedit(ed: &Editor) -> String {
    view(ed).preedit
}

pub(super) fn highlight_text(ed: &Editor) -> String {
    let view = view(ed);
    view.items[view.highlighted].clone()
}

/// 以 → 移到指定的候選。
pub(super) fn move_to(ed: &mut Editor, text: &str) {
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
    // 只剩不成立的注音時，唯一的候選是注音原文
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!(format!("{first}ㄅㄥˊ"), ed.display_commit());
}

/// 最後一個候選的文字。
fn last_text(ed: &Editor) -> String {
    texts(ed).last().expect("應該有候選").to_string()
}

/// 把反白移到最後一個候選。
fn highlight_last(ed: &mut Editor) {
    ed.shared.instant.highlight = ed.shared.instant.entries.len() - 1;
}

#[test]
fn end_jumps_to_raw_zhuyin() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_END));
    assert_eq!("ㄓㄍ", highlight_text(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("ㄓㄍ", ed.display_commit());
}

#[test]
fn end_reaches_raw_zhuyin_even_when_a_word_has_the_same_text() {
    // 詞庫中的單一符號本身也是詞
    let entries = &[("ㄏ", "ㄏ"), ("和", "ㄏㄜˊ"), ("好", "ㄏㄠˇ")];
    let mut ed = instant_editor(entries, &[]);
    type_keys(&mut ed, "c");
    press(&mut ed, SYM_END);
    let instant = &ed.shared.instant;
    assert!(instant.entries[instant.highlight].raw_zhuyin);
    assert_eq!("ㄏ", highlight_text(&ed));
}

#[test]
fn raw_zhuyin_is_last_candidate() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    assert_eq!("ㄓㄍ", last_text(&ed));
    assert_ne!("ㄓㄍ", texts(&ed)[0]);
}

#[test]
fn raw_zhuyin_keeps_tone_and_invalid_pending() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    type_keys(&mut ed, "5e1/6");
    assert_eq!("ㄓㄍㄅㄥˊ", last_text(&ed));
}

#[test]
fn raw_zhuyin_keeps_punctuation() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e<b");
    assert_eq!("ㄓㄍ，ㄖ", last_text(&ed));
}

#[test]
fn raw_zhuyin_follows_invalid_pending() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    type_keys(&mut ed, "5e1/6");
    // 直接換聲調，中間不經過成立的 ㄅㄥ，組字區的音節完全沒變
    type_keys(&mut ed, "3");
    assert_eq!("ㄅㄥˇ", ed.shared.syl.read().to_string());
    assert_eq!("ㄓㄍㄅㄥˇ", last_text(&ed));
}

#[test]
fn choosing_raw_zhuyin_commits_it() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    highlight_last(&mut ed);
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("ㄓㄍ", ed.display_commit());
}

#[test]
fn raw_zhuyin_after_confirmed_word() {
    let mut ed = instant_editor(CHINA, &[]);
    confirm_china(&mut ed);
    highlight_last(&mut ed);
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("中國ㄖ", ed.display_commit());
}

#[test]
fn final_text_does_not_repeat_raw_zhuyin() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    type_keys(&mut ed, "1/6");
    assert_eq!(vec!["ㄅㄥˊ"], texts(&ed));
    assert_eq!(Some("ㄅㄥˊ".to_owned()), ed.shared.instant_final_text());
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
fn tab_delete_do_nothing() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5eb");
    press(&mut ed, SYM_RIGHT);
    let shown = view(&ed);
    for key in [SYM_TAB, SYM_DELETE] {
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

const SKY: &[(&str, &str)] = &[("天", "ㄊㄧㄢ"), ("田", "ㄊㄧㄢˊ"), ("聽", "ㄊㄧㄥ")];

/// 輸入 ㄓㄍㄖ 並確認「中國」。
fn confirm_china(ed: &mut Editor) {
    type_keys(ed, "5eb");
    move_to(ed, "中國");
    press(ed, SYM_RETURN);
    assert_eq!("中國ㄖ", preedit(ed));
}

fn set_language(ed: &mut Editor, mode: LanguageMode) {
    ed.set_editor_options(|opt| opt.language_mode = mode);
}

/// Ctrl+數字加詞。
pub(super) fn add_phrase(ed: &mut Editor, len: u8) -> EditorKeyBehavior {
    let mut event = map_ascii(&QWERTY_MAP, b'0' + len);
    event.state = KeyboardEvent::builder().control().build().state;
    ed.process_keyevent(event)
}

fn user_words(ed: &Editor, zhuyin: &str) -> Vec<String> {
    let found = ed
        .shared
        .dict
        .user_dict
        .lookup(&syllables(zhuyin), LookupStrategy::Standard);
    found
        .into_iter()
        .map(|(wid, _)| ed.shared.string_table.get_text(wid).unwrap().to_owned())
        .collect()
}

#[test]
fn backspace_removes_one_symbol() {
    let mut ed = instant_editor(SKY, &[]);
    type_keys(&mut ed, "wu0");
    for want in ["ㄊㄧ", "ㄊ", ""] {
        assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_BACKSPACE));
        assert_eq!(want, preedit(&ed));
    }
    assert_eq!(EditorKeyBehavior::Ignore, press(&mut ed, SYM_BACKSPACE));
}

#[test]
fn backspace_reopens_previous_syllable() {
    let mut ed = instant_editor(SKY, &[]);
    type_keys(&mut ed, "wu0 ");
    press(&mut ed, SYM_BACKSPACE);
    assert_eq!("ㄊㄧ", preedit(&ed));
    type_keys(&mut ed, "/");
    assert_eq!("ㄊㄧㄥ", preedit(&ed));
    assert_eq!("聽", highlight_text(&ed));
}

#[test]
fn backspace_rejoins_automatically_split_syllable() {
    let mut ed = instant_editor(SKY, &[]);
    // ㄊㄧㄜ 查無此音，打 ㄜ 時自動切成 ㄊㄧ 與 ㄜ
    type_keys(&mut ed, "wuk");
    assert_eq!("ㄊㄧ ㄜ", preedit(&ed));
    press(&mut ed, SYM_BACKSPACE);
    assert_eq!("ㄊㄧ", preedit(&ed));
    // 改打 ㄢ 要與前面的 ㄊㄧ 合成同一個音
    type_keys(&mut ed, "0");
    assert_eq!("ㄊㄧㄢ", preedit(&ed));
    assert_eq!("天", highlight_text(&ed));
}

#[test]
fn backspace_keeps_syllable_ended_by_space() {
    let mut ed = instant_editor(SKY, &[]);
    type_keys(&mut ed, "wu k");
    press(&mut ed, SYM_BACKSPACE);
    type_keys(&mut ed, "0");
    assert_eq!("ㄊㄧ ㄢ", preedit(&ed));
}

#[test]
fn backspace_keeps_syllable_ended_by_tone() {
    let mut ed = instant_editor(&[("題", "ㄊㄧˊ"), ("天", "ㄊㄧㄢ")], &[]);
    type_keys(&mut ed, "wu6k");
    press(&mut ed, SYM_BACKSPACE);
    type_keys(&mut ed, "0");
    assert_eq!("ㄊㄧˊ ㄢ", preedit(&ed));
}

#[test]
fn backspace_removes_tone_first() {
    let mut ed = instant_editor(SKY, &[]);
    type_keys(&mut ed, "wu06");
    assert_eq!("ㄊㄧㄢˊ", preedit(&ed));
    press(&mut ed, SYM_BACKSPACE);
    assert_eq!("ㄊㄧㄢ", preedit(&ed));
}

#[test]
fn backspace_undoes_confirmation() {
    let mut ed = instant_editor(CHINA, &[]);
    confirm_china(&mut ed);
    press(&mut ed, SYM_BACKSPACE);
    assert_eq!("中國", preedit(&ed));
    press(&mut ed, SYM_BACKSPACE);
    let shown = view(&ed);
    assert_eq!("ㄓ ㄍ", shown.preedit);
    assert_eq!(0, shown.confirmed_len);
    assert!(texts(&ed).contains(&"中國") && texts(&ed).contains(&"這個"));
}

#[test]
fn backspace_deletes_confirmed_symbol() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e<b");
    assert_eq!("ㄓ ㄍ，ㄖ", preedit(&ed));
    move_to(&mut ed, "中國");
    press(&mut ed, SYM_RETURN);
    assert_eq!("中國，".len(), view(&ed).confirmed_len);
    for want in ["中國，", "中國", "ㄓ ㄍ"] {
        press(&mut ed, SYM_BACKSPACE);
        assert_eq!(want, preedit(&ed));
    }
}

#[test]
fn punctuation_keeps_pending_zhuyin() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e<");
    assert_eq!("ㄓ ㄍ，", preedit(&ed));
    let sentence = highlight_text(&ed);
    assert_eq!(3, sentence.chars().count());
    assert!(sentence.ends_with('，'));
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!(sentence, ed.display_commit());
}

#[test]
fn shift_letter_and_language_switch_keep_pending_zhuyin() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    set_language(&mut ed, LanguageMode::English);
    assert_eq!("ㄓ ㄍ", preedit(&ed));
    set_language(&mut ed, LanguageMode::Chinese);
    assert_eq!("ㄓ ㄍ", preedit(&ed));
    assert_eq!(2, ed.len());
    set_language(&mut ed, LanguageMode::English);
    type_keys(&mut ed, "A b");
    assert_eq!("ㄓ ㄍA b", preedit(&ed));
}

#[test]
fn invalid_syllable_becomes_text_on_language_switch() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    type_keys(&mut ed, "5e1/6");
    set_language(&mut ed, LanguageMode::English);
    assert_eq!("ㄓ ㄍㄅㄥˊ", preedit(&ed));
    let sentence = highlight_text(&ed);
    assert!(sentence.ends_with("ㄅㄥˊ"));
    press(&mut ed, SYM_RETURN);
    assert_eq!(sentence, ed.display_commit());
}

#[test]
fn keypad_digit_keeps_pending_zhuyin() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    ed.process_keyevent(map_ascii(&KEYPAD_MAP, b'1'));
    assert_eq!("ㄓ ㄍ1", preedit(&ed));
}

#[test]
fn symbol_menu_hides_and_restores_candidates() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    let before = view(&ed);
    type_keys(&mut ed, "`");
    assert!(ed.is_selecting());
    assert_eq!("ㄓ ㄍ", preedit(&ed));
    assert!(view(&ed).items.is_empty());
    press(&mut ed, SYM_ESC);
    assert_eq!(before, view(&ed));
}

#[test]
fn symbol_selected_by_api_is_appended() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e`");
    ed.select(0).unwrap();
    assert_eq!("ㄓ ㄍ…", preedit(&ed));
    assert!(highlight_text(&ed).ends_with('…'));
    type_keys(&mut ed, "`");
    ed.cancel_selecting().unwrap();
    type_keys(&mut ed, "b");
    assert_eq!("ㄓ ㄍ…ㄖ", preedit(&ed));
}

#[test]
fn unsupported_layout_resets_to_normal_mode() {
    let mut ed = instant_editor(&[CHINA, &[("新", "ㄒㄧㄣ")]].concat(), &[]);
    confirm_china(&mut ed);
    ed.set_syllable_editor(Box::new(Hsu::new()));
    assert_eq!(None, ed.instant_view());
    assert!(ed.is_empty());
    type_keys(&mut ed, "cen ");
    assert_eq!("新", ed.display());
}

#[test]
fn clearing_either_buffer_updates_candidates() {
    let mut ed = instant_editor(CHINA, &[]);
    confirm_china(&mut ed);
    ed.clear_syllable_editor();
    assert_eq!("中國", preedit(&ed));
    assert!(view(&ed).items.is_empty());
    ed.clear_composition_editor();
    assert_eq!("", preedit(&ed));
    type_keys(&mut ed, "5");
    assert_eq!("ㄓ", preedit(&ed));
}

#[test]
fn add_phrase_takes_last_characters_in_both_directions() {
    for dir in [
        UserPhraseAddDirection::Forward,
        UserPhraseAddDirection::Backward,
    ] {
        let mut ed = instant_editor(CHINA, &[]);
        ed.set_editor_options(|opt| opt.user_phrase_add_dir = dir);
        type_keys(&mut ed, "5eb");
        let sentence = highlight_text(&ed);
        assert_eq!(EditorKeyBehavior::Absorb, add_phrase(&mut ed, 3));
        assert_eq!(format!("加入：{sentence}"), ed.notification());
        assert_eq!("ㄓ ㄍ ㄖ", preedit(&ed));
        assert_eq!(sentence, highlight_text(&ed));
        // 只打聲母，也要補成完整讀音，之後打完整注音才找得到
        let reading = CHINA.iter().find(|(word, _)| *word == sentence).unwrap().1;
        assert_eq!(vec![sentence], user_words(&ed, reading));
    }
}

#[test]
fn add_phrase_longer_than_input_is_refused() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    assert_eq!(EditorKeyBehavior::Bell, add_phrase(&mut ed, 3));
    assert_eq!("加詞失敗：字數不符或夾雜符號", ed.notification());
    assert_eq!("ㄓ ㄍ", preedit(&ed));
}

#[test]
fn add_phrase_across_confirmed_boundary() {
    let mut ed = instant_editor(CHINA, &[]);
    confirm_china(&mut ed);
    assert_eq!(EditorKeyBehavior::Absorb, add_phrase(&mut ed, 3));
    assert_eq!(vec!["中國人"], user_words(&ed, "ㄓㄨㄥ ㄍㄨㄛˊ ㄖㄣˊ"));
    assert_eq!("中國ㄖ", preedit(&ed));
    let rest = highlight_text(&ed);
    press(&mut ed, SYM_RETURN);
    assert_eq!(format!("中國{rest}"), ed.display_commit());
}

#[test]
fn long_input_confirms_first_word() {
    let mut ed = instant_editor(CHINA, &[]);
    for typed in 1..=20 {
        type_keys(&mut ed, "5e");
        let shown = view(&ed);
        let confirmed = shown.preedit[..shown.confirmed_len].chars().count();
        let rest = shown.preedit[shown.confirmed_len..]
            .split_whitespace()
            .count();
        assert!(rest <= 30);
        assert_eq!(typed * 2, confirmed + rest);
        assert_eq!(typed * 2 > 30, confirmed > 0);
    }
    press(&mut ed, SYM_RETURN);
    assert_eq!(40, ed.display_commit().chars().count());
}

#[test]
fn threshold_sends_only_confirmed_words() {
    let mut ed = instant_editor(CHINA, &[]);
    ed.set_editor_options(|opt| opt.auto_commit_threshold = 2);
    assert_eq!(EditorKeyBehavior::Absorb, type_keys(&mut ed, "5eb "));
    assert_eq!("ㄓ ㄍ ㄖ", preedit(&ed));
    move_to(&mut ed, "中國");
    press(&mut ed, SYM_RETURN);
    // 確認後仍超過上限，先送出已確認的詞
    assert_eq!(EditorKeyBehavior::Commit, ed.last_key_behavior());
    assert_eq!("中國", ed.display_commit());
    assert_eq!("ㄖ", preedit(&ed));
    assert_eq!(0, view(&ed).confirmed_len);
    assert_eq!("人", highlight_text(&ed));
}

#[test]
fn history_is_untouched() {
    let history = |ed: &Editor| {
        let mut buf = vec![];
        ed.shared
            .dict
            .user_history
            .to_writer(&ed.shared.string_table, &mut buf)
            .unwrap();
        buf
    };
    let mut ed = instant_editor(CHINA, &[]);
    let before = history(&ed);
    for _ in 0..3 {
        confirm_china(&mut ed);
        assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
        type_keys(&mut ed, "5eb");
        ed.commit().unwrap();
    }
    assert_eq!(before, history(&ed));
}

#[test]
fn final_text_includes_everything() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    assert_eq!(None, ed.instant_final_text());
    assert!(ed.commit().is_err());
    confirm_china(&mut ed);
    type_keys(&mut ed, " 1/6");
    assert_eq!("中國ㄖ ㄅㄥˊ", preedit(&ed));
    assert_eq!(Some("中國人ㄅㄥˊ".to_owned()), ed.instant_final_text());
    ed.commit().unwrap();
    assert_eq!("中國人ㄅㄥˊ", ed.display_commit());
    assert_eq!(EditorKeyBehavior::Commit, ed.last_key_behavior());
    assert_eq!(None, ed.instant_final_text());
}

/// 輸入內容的多寡：文字符號以字數計算，因為確認過的英文字是一個符號。
fn amount(ed: &Editor) -> usize {
    let size = |symbol: &Symbol| symbol.to_char().map_or(1, |text| text.chars().count());
    let completed: usize = ed.symbols().iter().map(size).sum();
    completed + usize::from(ed.entering_syllable())
}

/// 已確認的文字，加上由組字區還原的按鍵。不支援還原時回傳 `None`。
fn typed_keys(ed: &Editor) -> Option<String> {
    let shared = &ed.shared;
    let pending = shared.syl.read();
    if !pending.is_empty() && !shared.is_known_syllable(pending) {
        return None;
    }
    let from = shared.instant.from();
    let full = shared.with_pending_syllable();
    let typed = shared.typed(&full.symbols()[from..], from)?;
    // 還原後重新組成音節，必須與組字區相同
    assert_eq!(
        full.symbols()[from..],
        shared.mix(&typed, &[]).symbols,
        "{:?}",
        typed
    );
    Some(shared.confirmed_text() + &typed.to_string())
}

#[test]
fn random_keys_keep_invariants() {
    let special = [
        SYM_LEFT,
        SYM_RIGHT,
        SYM_RIGHT,
        SYM_UP,
        SYM_DOWN,
        SYM_PAGEUP,
        SYM_PAGEDOWN,
        SYM_HOME,
        SYM_END,
        SYM_TAB,
        SYM_DELETE,
        SYM_RETURN,
        SYM_RETURN,
        SYM_BACKSPACE,
        SYM_BACKSPACE,
        SYM_ESC,
    ];
    let typed = b"5e5eb5j/eji6bp6wu01/67 34<>AZ`";
    let words = [
        "google", "meeting ", "by", "good ", "morning", "iphone", "Claude", "T", "vm4", "A", "xqz",
        "ji3", "rup ", "wu0 ", "e93", "you ", "how ", "I ", "a ", "i ", " ", "a", "k", "j", "u",
        "p",
    ];
    // 可用環境變數指定「起點,數量」執行更多組
    let range = std::env::var("CHEWING_FUZZ_SEEDS").unwrap_or("0,15".into());
    let (first, count) = range.split_once(',').expect("格式為「起點,數量」");
    let first: u64 = first.parse().unwrap();
    for seed in first..first + count.parse::<u64>().unwrap() {
        let mut rng = Lcg(seed);
        let entries = [&china_and_collapse(), SKY].concat();
        let user_words = &[("中華民國", "ㄓ ㄍ")];
        // 一半的種子使用每個按鍵都成立的詞典，並且打任意的字母
        let letters = seed % 2 == 1;
        let mut ed = if letters {
            english_editor(&entries, user_words)
        } else {
            instant_editor(&entries, user_words)
        };
        let keymap = if seed % 4 == 3 {
            &INVERTED_DVORAK_MAP
        } else {
            &QWERTY_MAP
        };
        ed.set_editor_options(|opt| {
            opt.candidates_per_page = 1 + seed as usize % 5;
            opt.candidates_per_row = seed as usize % 4;
            opt.auto_commit_threshold = 4 + seed as usize % 9;
        });
        for at in 0..200 {
            let at = format!("種子 {seed}，第 {at} 步");
            let before = view(&ed);
            let amount_before = amount(&ed);
            let confirmed = before.preedit[..before.confirmed_len].to_owned();
            let mut shrinks = false;
            match rng.below(20) {
                0..=7 if letters => {
                    let word = words[rng.below(words.len())];
                    for key in word.bytes() {
                        let before = typed_keys(&ed);
                        let was_confirmed = ed.shared.instant.confirmed.len();
                        let behavior = ed.process_keyevent(map_ascii(keymap, key));
                        shrinks |= behavior == EditorKeyBehavior::Commit;
                        let unchanged = ed.shared.instant.confirmed.len() == was_confirmed;
                        if key.is_ascii_alphabetic()
                            && behavior == EditorKeyBehavior::Absorb
                            && unchanged
                            && let (Some(before), Some(after)) = (before, typed_keys(&ed))
                        {
                            assert_eq!(format!("{before}{}", char::from(key)), after, "{at}");
                        }
                    }
                }
                0..=10 => {
                    let key = typed[rng.below(typed.len())];
                    ed.process_keyevent(map_ascii(keymap, key));
                }
                11..=17 => {
                    let key = special[rng.below(special.len())];
                    shrinks = key == SYM_BACKSPACE || key == SYM_ESC;
                    let behavior = press(&mut ed, key);
                    if key == SYM_RETURN && !before.items.is_empty() {
                        let want = confirmed + &before.items[before.highlighted];
                        // 送出的部分加上留在組字區的部分，必須以反白的文字開頭
                        let mut got = String::new();
                        if behavior == EditorKeyBehavior::Commit {
                            got.push_str(ed.display_commit());
                        }
                        got.push_str(&preedit(&ed));
                        assert!(got.starts_with(&want), "{at}：{got} 應以 {want} 開頭");
                    }
                }
                18 => {
                    let chinese = ed.editor_options().language_mode == LanguageMode::Chinese;
                    let mode = if chinese {
                        LanguageMode::English
                    } else {
                        LanguageMode::Chinese
                    };
                    set_language(&mut ed, mode);
                }
                _ => {
                    add_phrase(&mut ed, 2 + rng.below(3) as u8);
                }
            }
            let after = view(&ed);
            assert!(
                after.items.is_empty() || after.highlighted < after.items.len(),
                "{at}"
            );
            assert!(after.preedit.is_char_boundary(after.confirmed_len), "{at}");
            assert_eq!(after.items.is_empty(), after.total_pages == 0, "{at}");
            if !shrinks && ed.last_key_behavior() != EditorKeyBehavior::Commit {
                assert!(
                    amount(&ed) >= amount_before,
                    "{at}：輸入的內容消失了\n之前 {before:?}\n之後 {after:?}"
                );
            }
            assert_eq!(ed.shared.com.len(), ed.shared.com.cursor(), "{at}");
        }
    }
}

#[test]
fn added_phrase_is_saved_to_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut ed = instant_editor(CHINA, &[]);
    ed.shared.user_datadir = Some(dir.path().to_owned());
    type_keys(&mut ed, "5eb");
    let sentence = highlight_text(&ed);
    assert_eq!(EditorKeyBehavior::Absorb, add_phrase(&mut ed, 3));
    // 前端切換視窗時會從磁碟重新載入
    let saved = std::fs::read_to_string(dir.path().join("user_dict.csv")).unwrap();
    assert!(saved.contains(&sentence), "{saved}");
}

#[test]
fn symbol_menu_cannot_select_words() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    move_to(&mut ed, "中");
    press(&mut ed, SYM_RETURN);
    assert_eq!("中ㄍ", preedit(&ed));
    type_keys(&mut ed, "`");
    let menu = ed.all_candidates().unwrap();
    for key in ["j", "k"] {
        assert_eq!(EditorKeyBehavior::Bell, type_keys(&mut ed, key));
        assert_eq!(menu, ed.all_candidates().unwrap());
    }
    press(&mut ed, SYM_ESC);
    let rest = highlight_text(&ed);
    press(&mut ed, SYM_RETURN);
    assert_eq!(format!("中{rest}"), ed.display_commit());
}

#[test]
fn enter_never_drops_unconfirmed_input() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e ");
    move_to(&mut ed, "中");
    press(&mut ed, SYM_RETURN);
    // 無論什麼原因沒有候選，都不可只送出前半段
    ed.shared.instant.entries.clear();
    assert_eq!(EditorKeyBehavior::Bell, ed.shared.confirm_instant());
    assert_eq!("中ㄍ", preedit(&ed));
}

#[test]
fn finishing_syllable_keeps_highlight() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5eb");
    press(&mut ed, SYM_RIGHT);
    press(&mut ed, SYM_RIGHT);
    let shown = view(&ed);
    assert_ne!(0, shown.highlighted);
    // 前端在處理 Enter 之前才同步中英文模式
    set_language(&mut ed, LanguageMode::English);
    assert_eq!(shown, view(&ed));
    press(&mut ed, SYM_RETURN);
    let after = view(&ed);
    let got = ed.display_commit().to_owned() + &after.preedit;
    assert!(got.starts_with(&shown.items[shown.highlighted]));
}
