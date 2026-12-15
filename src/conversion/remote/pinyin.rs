//! 音節轉漢語拼音。

use crate::zhuyin::{Bopomofo, Bopomofo::*, Syllable};

/// 將音節轉成不含聲調的漢語拼音。
///
/// 空音節或只有聲調時回傳 `None`。不存在的拼法（例如 ㄅㄩㄦ）仍會組出字串，
/// 由遠端決定是否查無結果。
pub fn to_pinyin(syl: Syllable) -> Option<String> {
    let (initial, medial, rime) = (syl.initial(), syl.medial(), syl.rime());
    let Some(initial) = initial else {
        return zero_initial(medial, rime);
    };
    let final_ = match (medial, rime) {
        // ㄓㄔㄕㄖㄗㄘㄙ 單獨成音時要補 i，其餘只有聲母的是不完整音節
        (None, None) if matches!(initial, ZH | CH | SH | R | Z | C | S) => "i".to_owned(),
        (None, None) => String::new(),
        (Some(U), Some(ENG)) if matches!(initial, P | F) => "eng".to_owned(),
        (Some(IU), rime) => iu_final(initial, rime),
        (medial, rime) => common_final(medial, rime),
    };
    Some(format!("{}{final_}", initial_letters(initial)))
}

fn initial_letters(initial: Bopomofo) -> &'static str {
    match initial {
        B => "b",
        P => "p",
        M => "m",
        F => "f",
        D => "d",
        T => "t",
        N => "n",
        L => "l",
        G => "g",
        K => "k",
        H => "h",
        J => "j",
        Q => "q",
        X => "x",
        ZH => "zh",
        CH => "ch",
        SH => "sh",
        R => "r",
        Z => "z",
        C => "c",
        S => "s",
        _ => "",
    }
}

fn rime_letters(rime: Option<Bopomofo>) -> &'static str {
    match rime {
        Some(A) => "a",
        Some(O) => "o",
        Some(E) | Some(EH) => "e",
        Some(AI) => "ai",
        Some(EI) => "ei",
        Some(AU) => "ao",
        Some(OU) => "ou",
        Some(AN) => "an",
        Some(EN) => "en",
        Some(ANG) => "ang",
        Some(ENG) => "eng",
        Some(ER) => "er",
        _ => "",
    }
}

/// 有聲母、介音不是 ㄩ 的韻母。
fn common_final(medial: Option<Bopomofo>, rime: Option<Bopomofo>) -> String {
    match (medial, rime) {
        (Some(I), Some(OU)) => "iu".into(),
        (Some(I), Some(EN)) => "in".into(),
        (Some(I), Some(ENG)) => "ing".into(),
        (Some(I), rime) => format!("i{}", rime_letters(rime)),
        (Some(U), Some(EI)) => "ui".into(),
        (Some(U), Some(EN)) => "un".into(),
        (Some(U), Some(ENG)) => "ong".into(),
        // ㄏㄨㄜ 等罕用拼法比照 ㄏㄨㄛ
        (Some(U), Some(E)) => "uo".into(),
        (Some(U), rime) => format!("u{}", rime_letters(rime)),
        (_, rime) => rime_letters(rime).into(),
    }
}

/// 有聲母、介音是 ㄩ 的韻母。
fn iu_final(initial: Bopomofo, rime: Option<Bopomofo>) -> String {
    match rime {
        // 只有 ㄋㄩ、ㄌㄩ 需要寫成 v，與 ㄋㄨ、ㄌㄨ 區別
        None if matches!(initial, J | Q | X) => "u".into(),
        None => "v".into(),
        Some(EN) => "un".into(),
        Some(ENG) => "iong".into(),
        rime => format!("u{}", rime_letters(rime)),
    }
}

/// 沒有聲母的音節。
fn zero_initial(medial: Option<Bopomofo>, rime: Option<Bopomofo>) -> Option<String> {
    Some(match (medial, rime) {
        (None, None) => return None,
        // 遠端以 ei 表示「欸」
        (None, Some(EH)) => "ei".into(),
        (None, rime) => rime_letters(rime).into(),
        (Some(I), None) => "yi".into(),
        (Some(I), Some(EN)) => "yin".into(),
        (Some(I), Some(ENG)) => "ying".into(),
        (Some(I), rime) => format!("y{}", rime_letters(rime)),
        (Some(U), None) => "wu".into(),
        (Some(U), Some(E)) => "wo".into(),
        (Some(U), rime) => format!("w{}", rime_letters(rime)),
        (_, None) => "yu".into(),
        (_, Some(EN)) => "yun".into(),
        (_, Some(ENG)) => "yong".into(),
        (_, rime) => format!("yu{}", rime_letters(rime)),
    })
}

#[cfg(test)]
mod tests {
    use super::to_pinyin;
    use crate::{
        editor::zhuyin_layout::{Pinyin, SyllableEditor},
        input::keymap::{QWERTY_MAP, map_ascii},
        syl,
        zhuyin::{Bopomofo, Bopomofo::*, BopomofoKind, Syllable},
    };

    fn rows() -> impl Iterator<Item = (&'static str, &'static str)> {
        include_str!("testdata/syllables.tsv")
            .lines()
            .map(|line| line.split_once('\t').expect("每行應為「注音\\t拼音」"))
    }

    #[test]
    fn matches_golden_table() {
        for (zhuyin, pinyin) in rows() {
            assert_eq!(
                Some(pinyin),
                to_pinyin(zhuyin.parse().unwrap()).as_deref(),
                "{zhuyin}"
            );
        }
        assert_eq!(437, rows().count());
    }

    #[test]
    fn ignores_tone() {
        assert_eq!(Some("hao".into()), to_pinyin(syl![H, AU, TONE3]));
    }

    #[test]
    fn empty_or_tone_only_is_none() {
        assert_eq!(None, to_pinyin(Syllable::new()));
        assert_eq!(None, to_pinyin(syl![TONE4]));
    }

    #[test]
    fn every_combination_is_ascii_or_none() {
        // 使用者可能拼出不存在的音節，不論哪種組合都不能當掉或產生奇怪的字元
        let of_kind = |kind: BopomofoKind| {
            let mut all: Vec<Option<Bopomofo>> = vec![None];
            all.extend(
                "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦ"
                    .chars()
                    .map(|c| Bopomofo::try_from(c).unwrap())
                    .filter(|b| b.kind() == kind)
                    .map(Some),
            );
            all
        };
        let mut count = 0;
        for initial in of_kind(BopomofoKind::Initial) {
            for medial in of_kind(BopomofoKind::Medial) {
                for rime in of_kind(BopomofoKind::Rime) {
                    let mut syl = Syllable::new();
                    for b in [initial, medial, rime].into_iter().flatten() {
                        syl.update(b);
                    }
                    match to_pinyin(syl) {
                        Some(p) => assert!(
                            !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase()),
                            "{syl}: {p}"
                        ),
                        None => assert!(syl.is_empty(), "{syl}"),
                    }
                    count += 1;
                }
            }
        }
        assert_eq!(22 * 4 * 14, count);
    }

    #[test]
    fn round_trips_through_hanyu_pinyin_layout() {
        // 既有的漢語拼音鍵盤解析不回原音節者
        const AMBIGUOUS: &[&str] = &[
            "ㄆㄨㄥ", // 同 ㄆㄥ，漢語拼音只有 peng
            "ㄈㄨㄥ", // 同 ㄈㄥ，漢語拼音只有 feng
            "ㄌㄩㄢ", // 罕用，借用 ㄌㄨㄢ 的 luan
            "ㄏㄨㄜ", // 罕用，借用 ㄏㄨㄛ 的 huo
            "ㄑㄩㄜ", // 罕用，借用 ㄑㄩㄝ 的 que
            "ㄝ",     // 遠端以 ei 表示「欸」
            "ㄧㄜ",   // 罕用，借用 ㄧㄝ 的 ye
            "ㄧㄞ",   // 「崖」的台灣讀音，既有鍵盤不認得 yai，遠端認得
            "ㄨㄜ",   // 罕用，借用 ㄨㄛ 的 wo
        ];
        let mut mismatched = vec![];
        for (zhuyin, pinyin) in rows() {
            let expected: Syllable = zhuyin.parse().unwrap();
            if !expected.has_medial() && !expected.has_rime() {
                continue;
            }
            let mut layout = Pinyin::hanyu();
            for key in pinyin.bytes().chain([b' ']) {
                layout.key_press(map_ascii(&QWERTY_MAP, key));
            }
            let mut actual = layout.read();
            actual.remove_tone();
            if actual != expected {
                mismatched.push((zhuyin, pinyin, actual.to_string()));
            }
        }
        let names: Vec<_> = mismatched.iter().map(|m| m.0).collect();
        assert_eq!(AMBIGUOUS, names, "{mismatched:?}");
    }
}
