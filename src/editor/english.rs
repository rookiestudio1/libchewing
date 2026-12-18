//! 內建的英文詞表。
//!
//! 來源與授權見 `data/english-LICENSE.txt`。

use std::cmp::Ordering;

/// 排序過的小寫英文字，每行一個。
const WORDS: &str = include_str!("data/english.txt");
/// `WORDS` 沒有收錄的常用新字、專有名詞與縮寫，每行一個。
///
/// 以正確的大小寫記錄（例如 `Taiwan`、`iPhone`），依小寫排序。
const EXTRA: &str = include_str!("data/english_extra.txt");

/// 是否為英文字，不分大小寫。
pub(crate) fn is_word(text: &str) -> bool {
    canonical(text).is_some()
}

/// 是否有英文字以 `text` 開頭，包含完全相同的字，不分大小寫。
pub(crate) fn is_prefix(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    !text.is_empty()
        && [WORDS, EXTRA].iter().any(|list| {
            let word = first_from(list, &text);
            word.len() >= text.len() && word[..text.len()].eq_ignore_ascii_case(&text)
        })
}

/// 詞表中與 `text` 不分大小寫相同的字，也就是這個字的正確寫法。
pub(crate) fn canonical(text: &str) -> Option<&'static str> {
    let text = text.to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }
    [WORDS, EXTRA]
        .into_iter()
        .map(|list| first_from(list, &text))
        .find(|word| word.eq_ignore_ascii_case(&text))
}

/// 不分大小寫比較詞表中的字與小寫的 `text`。
fn compare(word: &str, text: &str) -> Ordering {
    let word = word.bytes().map(|b| b.to_ascii_lowercase());
    word.cmp(text.bytes())
}

/// 詞表中第一個不小於 `text`（小寫）的字，不分大小寫比較，沒有時為空字串。
///
/// 直接在文字上二分搜尋。輸入法會載入每個程式，不另外建立索引才不會增加記憶體。
fn first_from<'a>(list: &'a str, text: &str) -> &'a str {
    let line_start = |at: usize| list[..at].rfind('\n').map_or(0, |end| end + 1);
    let line = |start: usize| list[start..].split('\n').next().unwrap_or_default();
    // `low` 與 `high` 都是行首，答案在兩者之間（可以是 `high`）
    let (mut low, mut high) = (0, list.len());
    while low < high {
        let start = line_start((low + high) / 2);
        let word = line(start);
        if compare(word, text) == Ordering::Less {
            low = start + word.len() + 1;
        } else {
            high = start;
        }
    }
    line(low.min(list.len()))
}

#[cfg(test)]
mod tests {
    use super::{EXTRA, WORDS, canonical, first_from, is_prefix, is_word};

    #[test]
    fn finds_words_and_prefixes() {
        for word in ["the", "meeting", "Google", "APP", "zoom"] {
            assert!(is_word(word), "{word}");
            assert!(is_prefix(word), "{word}");
        }
        assert!(is_prefix("meeti") && !is_word("meeti"));
        for text in ["", "a", "xqz", "meetingg", "中", "it's"] {
            assert!(!is_word(text), "{text}");
        }
        assert!(!is_prefix("xqz") && !is_prefix(""));
    }

    #[test]
    fn canonical_spelling() {
        assert_eq!(Some("iPhone"), canonical("iphone"));
        assert_eq!(Some("iPhone"), canonical("IPHONE"));
        assert_eq!(Some("API"), canonical("api"));
        assert_eq!(Some("git"), canonical("git"));
        assert_eq!(Some("meeting"), canonical("meeting"));
        assert_eq!(None, canonical("xqz"));
        assert_eq!(None, canonical("ipho"));
        assert!(is_word("iPhone") && is_prefix("ipho") && is_prefix("IPHO"));
    }

    #[test]
    fn lists_are_sorted_lines() {
        let lines = |list: &'static str| list.split_terminator('\n').collect::<Vec<_>>();
        let words = lines(WORDS);
        assert!(words.is_sorted_by(|a, b| a < b));
        let lowercase = |w: &&str| w.len() > 1 && w.bytes().all(|b| b.is_ascii_lowercase());
        assert!(words.iter().all(lowercase));
        // 額外的字記錄正確寫法，依小寫排序
        let extra = lines(EXTRA);
        let lower = |w: &&str| w.to_ascii_lowercase();
        assert!(extra.is_sorted_by(|a, b| lower(a) < lower(b)));
        let letters = |w: &&str| w.len() > 1 && w.bytes().all(|b| b.is_ascii_alphabetic());
        assert!(extra.iter().all(letters));
        // 一般英文也有的字不能改成大寫
        for word in extra
            .iter()
            .filter(|w| w.bytes().any(|b| b.is_ascii_uppercase()))
        {
            assert_ne!(lower(word), first_from(WORDS, &lower(word)), "{word}");
        }
        for list in [words, extra] {
            // 頭、尾與中間的字都找得到
            assert!(list.iter().step_by(97).all(|w| is_word(w)));
            assert!(is_word(list[0]) && is_word(list[list.len() - 1]));
        }
    }
}
