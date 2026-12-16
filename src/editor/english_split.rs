//! 在使用者輸入的按鍵中找出英文字。

use std::{cmp::Reverse, collections::BTreeSet, ops::Range};

/// 單獨成塊的英文字最少的字母數。
const MIN_WHOLE: usize = 2;
/// 從句子裡切出來的英文字最少的字母數。太短容易與中文混淆。
const MIN_INSIDE: usize = 4;
/// 最長的英文字，避免輸入很長時變慢。
const MAX_WORD: usize = 30;

/// 未確認內容的一格。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cell {
    /// 可以當成英文的按鍵，保留大小寫。
    Letter(char),
    /// 其他注音或聲調鍵。
    Key,
    /// 標點等文字符號。
    Text,
}

/// 一段按鍵當成中文時的樣子。需要重新組成音節，所以只在無法決定時詢問。
pub(crate) trait Chinese {
    /// 是否剛好是一個中文詞。
    fn is_single_word(&self, range: Range<usize>) -> bool;
    /// 是否每個音節都有介音或韻母。
    fn is_complete(&self, range: Range<usize>) -> bool;
    /// 中文整句中，是否有一個詞涵蓋整個範圍。
    fn is_inside_word(&self, range: &Range<usize>) -> bool;
}

/// 判斷文字是否為英文的依據，都不分大小寫。
pub(crate) trait Lexicon {
    fn is_word(&self, text: &str) -> bool;
    /// 是否有英文字以它開頭，包含完全相同的字。
    fn is_prefix(&self, text: &str) -> bool;
    /// 使用者選過的字。
    fn is_chosen(&self, text: &str) -> bool;
}

/// 應該當成英文的範圍，依序且不重疊。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) english: Vec<Range<usize>>,
    /// 是英文字，但也剛好是一個中文詞，所以沒有列入 `english`。
    pub(crate) uncertain: Vec<Range<usize>>,
}

/// 一段按鍵的初步判斷。
enum Verdict {
    /// 當成英文的部分，可能沒有。
    Certain(Vec<Range<usize>>),
    /// 整段是詞表中的字。
    KnownWord,
    /// 只有一個大寫字母，例如英文的 `I`，或是「A 方案」。
    Capital,
    /// 只有一個 `a` 或 `i`，旁邊確定是英文時才是英文。
    Article,
}

/// 找出應該當成英文的部分。`breaks` 為每次按空白鍵之後第一格的位置，
/// `after_english` 為前面已確認的內容是否以英文結尾。
pub(crate) fn split(
    cells: &[Cell],
    breaks: &BTreeSet<usize>,
    after_english: bool,
    lexicon: &dyn Lexicon,
    chinese: &dyn Chinese,
) -> Words {
    let tokens: Vec<_> = tokens(cells, breaks)
        .into_iter()
        .map(|token| (judge(cells, token.clone(), lexicon, chinese), token))
        .collect();
    let is_after_english =
        |token: &Range<usize>| token.start == 0 && after_english && breaks.contains(&0);
    let mut english: Vec<Range<usize>> = vec![];
    let mut undecided = vec![];
    for (at, (verdict, token)) in tokens.iter().enumerate() {
        // 隔著空白鍵的前後都像英文時，`you` 這類同時是中文詞的字也是英文
        let looks_english = |other: &(Verdict, Range<usize>)| {
            (other.1.start == token.end || other.1.end == token.start)
                && matches!(other.0, Verdict::KnownWord | Verdict::Capital)
        };
        let linked = at > 0 && looks_english(&tokens[at - 1])
            || tokens.get(at + 1).is_some_and(looks_english);
        match verdict {
            Verdict::Certain(words) => english.extend_from_slice(words),
            Verdict::KnownWord | Verdict::Capital if linked => english.push(token.clone()),
            _ => undecided.push((verdict, token)),
        }
    }
    // 旁邊已經確定是英文的也是英文，一直推到沒有變化為止
    let spread = |undecided: &mut Vec<(&Verdict, &Range<usize>)>, english: &mut Vec<_>| {
        let mut changed = true;
        while changed {
            changed = false;
            undecided.retain(|(_, token)| {
                let touches =
                    |word: &Range<usize>| word.end == token.start || word.start == token.end;
                let linked = is_after_english(token) || english.iter().any(touches);
                if linked {
                    english.push((*token).clone());
                    changed = true;
                }
                !linked
            });
        }
    };
    spread(&mut undecided, &mut english);
    // 需要轉換的最後才詢問，結果也可能影響旁邊的字
    undecided.retain(|(verdict, token)| {
        let certain =
            matches!(verdict, Verdict::KnownWord) && !chinese.is_single_word((*token).clone());
        if certain {
            english.push((*token).clone());
        }
        !certain
    });
    spread(&mut undecided, &mut english);
    let uncertain = undecided
        .into_iter()
        .filter(|(verdict, _)| matches!(verdict, Verdict::KnownWord))
        .map(|(_, token)| token.clone())
        .collect();
    english.sort_by_key(|word| word.start);
    Words { english, uncertain }
}

fn judge(
    cells: &[Cell],
    token: Range<usize>,
    lexicon: &dyn Lexicon,
    chinese: &dyn Chinese,
) -> Verdict {
    let whole = letters(cells, token.clone());
    if let Some(text) = &whole
        && text.starts_with(|ch: char| ch.is_ascii_uppercase())
        && text.len() < MIN_WHOLE
    {
        return Verdict::Capital;
    }
    if matches!(whole.as_deref(), Some("a" | "i")) {
        return Verdict::Article;
    }
    if let Some(text) = whole.filter(|text| text.len() >= MIN_WHOLE)
        && text.starts_with(|ch: char| ch.is_ascii_lowercase())
    {
        if lexicon.is_chosen(&text) {
            return Verdict::Certain(vec![token]);
        }
        if lexicon.is_word(&text) {
            return Verdict::KnownWord;
        }
    }
    // 「較高」的按鍵 rulel 含有 rule，但中文剛好是一個詞
    let accepts = |word: &Range<usize>, text: &str| {
        lexicon.is_chosen(text) || lexicon.is_word(text) && !chinese.is_inside_word(word)
    };
    if let Some(capital) = capital_run(cells, token.clone())
        && let Some(text) = letters(cells, capital.clone())
        && (lexicon.is_prefix(&text)
            // 「T恤」的後半是完整的注音
            || !chinese.is_complete(capital.start + 1..capital.end))
    {
        let mut words = scan(cells, token.start..capital.start, &accepts);
        words.push(capital);
        return Verdict::Certain(words);
    }
    let mut words = scan(cells, token.clone(), &accepts);
    // 還在打更長的字時維持英文
    if let Some(last) = words.last_mut()
        && let Some(text) = letters(cells, last.start..token.end)
        && lexicon.is_prefix(&text)
    {
        last.end = token.end;
    }
    Verdict::Certain(words)
}

/// 全部內容是不是只有一串字母，是的話回傳文字。
pub(crate) fn whole_word(cells: &[Cell], breaks: &BTreeSet<usize>) -> Option<String> {
    let mut tokens = tokens(cells, breaks).into_iter();
    let token = tokens.next().filter(|token| *token == (0..cells.len()))?;
    letters(cells, token).filter(|text| text.len() >= MIN_WHOLE)
}

/// 以空白鍵與文字符號分開的每一段按鍵。
fn tokens(cells: &[Cell], breaks: &BTreeSet<usize>) -> Vec<Range<usize>> {
    let mut tokens: Vec<Range<usize>> = vec![];
    for (at, cell) in cells.iter().enumerate() {
        match tokens.last_mut() {
            _ if *cell == Cell::Text => {}
            Some(last) if last.end == at && !breaks.contains(&at) => last.end += 1,
            _ => tokens.push(at..at + 1),
        }
    }
    tokens
}

/// 範圍內全部是字母時的文字。
fn letters(cells: &[Cell], range: Range<usize>) -> Option<String> {
    let letter = |cell: &Cell| match cell {
        Cell::Letter(ch) => Some(*ch),
        _ => None,
    };
    cells[range].iter().map(letter).collect()
}

/// 從第一個大寫字母到結尾都是字母的範圍。
fn capital_run(cells: &[Cell], token: Range<usize>) -> Option<Range<usize>> {
    let tail = cells[token.clone()]
        .iter()
        .rposition(|cell| !matches!(cell, Cell::Letter(_)))
        .map_or(token.start, |at| token.start + at + 1);
    let start = (tail..token.end)
        .find(|at| matches!(cells[*at], Cell::Letter(ch) if ch.is_ascii_uppercase()))?;
    (token.end - start >= MIN_WHOLE).then_some(start..token.end)
}

/// 在中文之間找英文字。涵蓋的字母愈多愈好，相同時字數愈少愈好，再相同時愈早開始愈好。
fn scan(
    cells: &[Cell],
    range: Range<usize>,
    accepts: &dyn Fn(&Range<usize>, &str) -> bool,
) -> Vec<Range<usize>> {
    // 從後往前計算，第 i 項為從第 i 格開始的最佳結果：（字母數, 字數）與第一個字
    type Best = ((usize, Reverse<usize>), Option<Range<usize>>);
    let nothing: Best = ((0, Reverse(0)), None);
    let mut best = vec![nothing; range.len() + 1];
    for at in (0..range.len()).rev() {
        best[at] = best[at + 1].clone();
        let start = range.start + at;
        let mut text = String::new();
        for (len, cell) in (1..).zip(&cells[start..range.end.min(start + MAX_WORD)]) {
            let Cell::Letter(ch) = cell else {
                break;
            };
            text.push(*ch);
            if len < MIN_INSIDE || !accepts(&(start..start + len), &text) {
                continue;
            }
            let (covered, Reverse(count)) = best[at + len].0;
            let score = (covered + len, Reverse(count + 1));
            if score >= best[at].0 {
                best[at] = (score, Some(start..start + len));
            }
        }
    }
    let mut words = vec![];
    let mut at = 0;
    while let Some(word) = &best[at].1 {
        words.push(word.clone());
        at = word.end - range.start;
    }
    words
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, ops::Range};

    use super::{Cell, Chinese, Lexicon, split, whole_word};
    use Reading::{Complete, Loose, SingleWord};

    /// 任何範圍當成中文時的樣子。
    #[derive(Clone, Copy, PartialEq)]
    enum Reading {
        /// 只有聲母，但剛好是一個詞。
        SingleWord,
        Complete,
        Loose,
    }

    struct Fake<'a>(Reading, &'a [Range<usize>]);

    impl Chinese for Fake<'_> {
        fn is_single_word(&self, _range: Range<usize>) -> bool {
            self.0 == SingleWord
        }
        fn is_complete(&self, _range: Range<usize>) -> bool {
            self.0 == Complete
        }
        fn is_inside_word(&self, range: &Range<usize>) -> bool {
            let covers = |it: &Range<usize>| it.start <= range.start && range.end <= it.end;
            self.1.iter().any(covers)
        }
    }

    struct Dictionary;

    impl Lexicon for Dictionary {
        fn is_word(&self, text: &str) -> bool {
            WORDS.contains(&&*text.to_lowercase())
        }
        fn is_prefix(&self, text: &str) -> bool {
            WORDS.iter().any(|w| w.starts_with(&text.to_lowercase()))
        }
        fn is_chosen(&self, text: &str) -> bool {
            text.eq_ignore_ascii_case("zzbot")
        }
    }

    const WORDS: &[&str] = &[
        "google", "good", "morning", "meet", "meeting", "by", "rule", "how", "are", "you", "app",
        "claude",
    ];

    /// 字母為可當英文的鍵，空格為斷點，`，` 為文字符號，其他為注音或聲調鍵。
    fn cells(keys: &str) -> (Vec<Cell>, BTreeSet<usize>) {
        let (mut cells, mut breaks) = (vec![], BTreeSet::new());
        for key in keys.chars() {
            match key {
                ' ' => {
                    breaks.insert(cells.len());
                }
                '，' => cells.push(Cell::Text),
                _ if key.is_ascii_alphabetic() => cells.push(Cell::Letter(key)),
                _ => cells.push(Cell::Key),
            }
        }
        (cells, breaks)
    }

    fn cut(keys: &str, reading: Reading) -> Vec<String> {
        cut_around(keys, reading, &[])
    }

    fn cut_around(keys: &str, reading: Reading, chinese: &[Range<usize>]) -> Vec<String> {
        cut_all(keys, reading, chinese).0
    }

    /// 當成英文的字，以及無法確定的字。
    fn cut_all(
        keys: &str,
        reading: Reading,
        chinese: &[Range<usize>],
    ) -> (Vec<String>, Vec<String>) {
        let (cells, breaks) = cells(keys);
        let typed: Vec<_> = keys.chars().filter(|key| *key != ' ').collect();
        let texts = |ranges: Vec<Range<usize>>| {
            let text = |range: Range<usize>| typed[range].iter().collect();
            ranges.into_iter().map(text).collect()
        };
        let found = split(&cells, &breaks, false, &Dictionary, &Fake(reading, chinese));
        (texts(found.english), texts(found.uncertain))
    }

    #[test]
    fn whole_token_follows_the_dictionary() {
        assert_eq!(vec!["google"], cut("google", Loose));
        assert_eq!(vec!["by"], cut("by", Loose));
        assert!(cut("by", SingleWord).is_empty());
        // 不可再被 4 個字母的規則切走
        assert!(cut("rule", SingleWord).is_empty());
        // 選過的字優先
        assert_eq!(vec!["zzbot"], cut("zzbot", SingleWord));
        assert!(cut("xqz", Loose).is_empty());
        assert!(cut("", Loose).is_empty());
    }

    #[test]
    fn spaces_separate_tokens() {
        assert_eq!(vec!["good", "morning"], cut("good morning", Loose));
        assert_eq!(vec!["good", "morning"], cut(" good  morning ", Loose));
        assert_eq!(vec!["how", "are", "you"], cut("how are you", Loose));
        assert!(cut("goo gle", Loose).is_empty());
    }

    #[test]
    fn neighbors_decide_words_that_are_also_chinese() {
        let words = |keys| cut_all(keys, SingleWord, &[]);
        let all = |it: &[&str]| it.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        assert_eq!((all(&["how", "are", "you"]), vec![]), words("how are you"));
        assert_eq!((all(&["zzbot", "you"]), vec![]), words("zzbot you"));
        assert_eq!((all(&["I", "you"]), vec![]), words("I you"));
        assert_eq!((all(&["A", "meet"]), vec![]), words("A meet3"));
        assert_eq!((all(&["meet", "you"]), vec![]), words("3meet you"));
        // 旁邊是中文或標點時無法確定
        assert_eq!((vec![], all(&["you"])), words("ji3 you"));
        assert_eq!((vec![], all(&["you", "by"])), words("you，by"));
        assert_eq!((all(&["meet"]), all(&["you"])), words("meet3 you"));
        assert_eq!((vec![], vec![]), words("A az;"));
        // 單獨的 a 與 i 不能互相當成依據
        assert_eq!((all(&["meet", "a", "by"]), vec![]), words("3meet a by"));
        assert_eq!(
            (all(&["google", "a"]), vec![]),
            cut_all("google a", Loose, &[])
        );
        assert_eq!((vec![], vec![]), words("i a"));
    }

    #[test]
    fn words_inside_a_sentence_need_four_letters() {
        assert_eq!(vec!["meeting"], cut("rup wu0meetinge93", Loose));
        assert!(cut("wu0app", Loose).is_empty());
        assert_eq!(vec!["google", "meet"], cut("googlemeet3", Loose));
        assert_eq!(vec!["zzbot"], cut("wu0zzbot", Loose));
    }

    #[test]
    fn chinese_word_around_english_wins() {
        assert!(cut_around("3rulel", Loose, &[1..6]).is_empty());
        assert_eq!(vec!["rule"], cut_around("3rulel", Loose, &[1..3, 3..6]));
        assert_eq!(vec!["zzbot"], cut_around("3zzbot", Loose, &[0..6]));
        // 中文詞只涵蓋較短的英文字
        assert_eq!(
            vec!["meeting"],
            cut_around("3meeting", Loose, &[1..5, 5..8])
        );
    }

    #[test]
    fn longer_word_in_progress_stays_english() {
        assert_eq!(vec!["meeti"], cut("wu0meeti", Loose));
        assert_eq!(vec!["meet"], cut("wu0meetx", Loose));
        // 已經結束的詞塊不再等待更長的字
        assert_eq!(vec!["meet"], cut("wu0meet3i", Loose));
    }

    #[test]
    fn capital_starts_a_word() {
        assert_eq!(vec!["Cla"], cut("Cla", Complete)); // claude 的開頭
        assert_eq!(vec!["Xqzw"], cut("Xqzw", Loose));
        assert!(cut("Tvm", Complete).is_empty()); // T恤
        // 只有聲母時，即使剛好是中文詞也是英文
        assert_eq!(vec!["Xqz"], cut("Xqz", SingleWord));
        assert_eq!(vec!["Xqzw"], cut("ji3Xqzw", Loose));
        assert_eq!(vec!["Xqzw"], cut("ji3Xqzw vu,4", Loose));
        assert_eq!(vec!["meet", "Xqzw"], cut("ji3meetXqzw", Loose));
        assert!(cut("Byj3", Loose).is_empty()); // B組
        assert!(cut("A", Loose).is_empty());
    }

    #[test]
    fn punctuation_ends_a_word() {
        assert_eq!(vec!["google"], cut("google，xu3", Loose));
        assert_eq!(vec!["by"], cut("ji3，by", Loose));
    }

    #[test]
    fn whole_word_is_a_single_run_of_letters() {
        let whole = |keys| {
            let (cells, breaks) = cells(keys);
            whole_word(&cells, &breaks)
        };
        assert_eq!(Some("xqZ".to_owned()), whole("xqZ"));
        assert_eq!(Some("xqz".to_owned()), whole("xqz "));
        for keys in ["", "x", "x z", "xq3", "xq，"] {
            assert_eq!(None, whole(keys), "{keys}");
        }
    }
}
