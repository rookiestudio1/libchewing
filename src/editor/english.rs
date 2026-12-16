//! 內建的英文詞表。
//!
//! 來源與授權見 `data/english-LICENSE.txt`。

/// 排序過的小寫英文字，每行一個。
const WORDS: &str = include_str!("data/english.txt");
/// `WORDS` 沒有收錄的常用新字與縮寫，格式相同。
const EXTRA: &str = include_str!("data/english_extra.txt");

/// 是否為英文字，不分大小寫。
pub(crate) fn is_word(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    !text.is_empty()
        && [WORDS, EXTRA]
            .iter()
            .any(|list| first_from(list, &text) == text)
}

/// 是否有英文字以 `text` 開頭，包含完全相同的字，不分大小寫。
pub(crate) fn is_prefix(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    !text.is_empty()
        && [WORDS, EXTRA]
            .iter()
            .any(|list| first_from(list, &text).starts_with(&text))
}

/// 詞表中第一個不小於 `text` 的字，沒有時為空字串。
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
        if word < text {
            low = start + word.len() + 1;
        } else {
            high = start;
        }
    }
    line(low.min(list.len()))
}

#[cfg(test)]
mod tests {
    use super::{EXTRA, WORDS, is_prefix, is_word};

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
    fn lists_are_sorted_lowercase_lines() {
        for list in [WORDS, EXTRA] {
            let words: Vec<_> = list.split_terminator('\n').collect();
            assert!(words.is_sorted_by(|a, b| a < b));
            let lowercase = |w: &&str| w.len() > 1 && w.bytes().all(|b| b.is_ascii_lowercase());
            assert!(words.iter().all(lowercase));
            // 頭、尾與中間的字都找得到
            assert!(words.iter().step_by(97).all(|w| is_word(w)));
            assert!(is_word(words[0]) && is_word(words[words.len() - 1]));
        }
    }
}
