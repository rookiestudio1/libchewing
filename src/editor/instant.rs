//! 即時候選：組字區顯示注音，並隨時列出整句與開頭的詞供使用者逐詞確認。

use std::{collections::HashSet, ops::Range};

use super::{ConversionEngineKind, SharedState};
use crate::{
    conversion::{Composition, ConvertCtx, DecoderCtx, Selection, Symbol},
    dictionary::{CompositeEntry, LookupStrategy},
    user::corrections::CorrectionMarks,
    zhuyin::{Syllable, SyllableVec},
};

/// 反白的移動方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Move {
    Prev,
    Next,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
}

/// 反白移動後的位置。索引 0 為整句，獨佔一列；1 起為開頭的詞，共 `words` 個。
pub(crate) fn step(
    current: usize,
    words: usize,
    per_page: usize,
    per_row: usize,
    mv: Move,
) -> usize {
    let per_page = per_page.max(1);
    let per_row = per_row.clamp(1, per_page);
    let page = page_of(current, per_page);
    let last_page = page_of(words, per_page);
    // 第 0 頁的第一個是整句
    let page_start = |page: usize| if page == 0 { 0 } else { page * per_page + 1 };
    let next = match mv {
        Move::Prev => current.saturating_sub(1),
        Move::Next => current + 1,
        Move::Home => 0,
        Move::PageUp if page == 0 => current,
        Move::PageUp => page_start(page - 1),
        Move::PageDown if page == last_page => current,
        Move::PageDown => page_start(page + 1),
        Move::Up | Move::Down if current == 0 => usize::from(mv == Move::Down),
        Move::Up => {
            let at = (current - 1) % per_page;
            if at >= per_row {
                current - per_row
            } else if page == 0 {
                0
            } else {
                // 上一頁的最後一列可能沒有這一欄
                let last_row = (per_page - 1) / per_row * per_row;
                (page - 1) * per_page + 1 + (last_row + at).min(per_page - 1)
            }
        }
        Move::Down => {
            let at = (current - 1) % per_page;
            let col = at % per_row;
            let next_row = (at / per_row + 1) * per_row;
            if next_row < per_page {
                let below = page * per_page + 1 + (next_row + col).min(per_page - 1);
                // 這一頁沒有下一列時停在原處
                if page * per_page + 1 + next_row > words {
                    current
                } else {
                    below
                }
            } else if page < last_page {
                (page + 1) * per_page + 1 + col
            } else {
                current
            }
        }
    };
    next.min(words)
}

/// 索引所在的頁，從 0 起。整句在第 0 頁。
pub(crate) fn page_of(index: usize, per_page: usize) -> usize {
    index.saturating_sub(1) / per_page.max(1)
}

/// 已確認的詞或符號，`span` 為在組字區中的位置。
#[derive(Debug, Clone)]
pub(crate) struct Confirmed {
    pub(crate) span: Range<usize>,
    pub(crate) text: String,
    pub(crate) is_symbol: bool,
}

/// 一個候選。
///
/// `pieces` 為組成它的詞，位置相連，從第一個未確認的位置開始。
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) text: String,
    pub(crate) pieces: Vec<(Range<usize>, String)>,
}

#[derive(Debug, Default)]
pub(crate) struct InstantState {
    pub(crate) confirmed: Vec<Confirmed>,
    /// 第 0 筆為整句，其餘為開頭的詞。
    pub(crate) entries: Vec<Entry>,
    pub(crate) highlight: usize,
    computed_for: Option<Content>,
}

/// 決定候選的內容，沒有改變就不需要重新計算。
#[derive(Debug, PartialEq)]
struct Content {
    symbols: Vec<Symbol>,
    selections: Vec<Selection>,
    pending: Syllable,
    from: usize,
}

impl InstantState {
    /// 第一個未確認的位置。
    pub(crate) fn from(&self) -> usize {
        self.confirmed.last().map_or(0, |c| c.span.end)
    }
}

impl SharedState {
    /// 即時候選模式是否有作用。
    pub(crate) fn instant_active(&self) -> bool {
        self.options.instant_candidates
            && self.syl.supports_toneless()
            && matches!(
                self.options.conversion_engine,
                ConversionEngineKind::FuzzyChewingEngine | ConversionEngineKind::GoogleEngine
            )
    }
    /// 內容有變時重新計算候選，並把反白移回第一個。
    pub(crate) fn refresh_instant(&mut self) {
        self.confirm_leading_symbols();
        let content = Content {
            symbols: self.com.symbols().to_vec(),
            selections: self.com.selections().to_vec(),
            pending: self.syl.read(),
            from: self.instant.from(),
        };
        if self.instant.computed_for.as_ref() == Some(&content) {
            return;
        }
        let full = self.with_pending_syllable();
        self.instant.entries = self.compute_entries(&full, content.from);
        self.instant.highlight = 0;
        self.instant.computed_for = Some(content);
    }
    /// 未確認內容最前面的標點與英數沒有其他選擇，直接視為已確認。
    fn confirm_leading_symbols(&mut self) {
        loop {
            let from = self.instant.from();
            let Some(text) = self.com.symbol_at(from).and_then(|sym| sym.to_char()) else {
                break;
            };
            self.instant.confirmed.push(Confirmed {
                span: from..from + 1,
                text,
                is_symbol: true,
            });
        }
    }
    /// 組字區加上未完成的音節。不成立的音節不加入。
    fn with_pending_syllable(&self) -> Composition {
        let mut full = self.com.to_composition();
        let pending = self.syl.read();
        if self.is_known_syllable(pending) {
            full.push(Symbol::from(pending));
        }
        full
    }
    fn compute_entries(&self, full: &Composition, from: usize) -> Vec<Entry> {
        if from >= full.len() {
            return vec![];
        }
        let ctx = ConvertCtx {
            dict: &self.dict,
            string_table: &self.string_table,
        };
        // 已確認的詞在組字區中有選字，詞界不會跨過 `from`
        let pieces: Vec<_> = self
            .conv
            .convert(ctx, full)
            .into_iter()
            .next()
            .map(|best| best.intervals)
            .unwrap_or_default()
            .into_iter()
            .filter(|it| it.src.start >= from)
            .map(|it| (it.src.to_range(), it.text.into_string()))
            .collect();
        if pieces.is_empty() {
            return vec![];
        }
        let sentence = Entry {
            text: pieces.iter().map(|(_, text)| &**text).collect(),
            pieces,
        };
        let mut seen = HashSet::from([sentence.text.clone()]);
        let mut entries = vec![sentence];
        let syllables: Vec<Syllable> = full.symbols()[from..]
            .iter()
            .map_while(Symbol::to_syllable)
            .take(SyllableVec::MAX_LEN)
            .collect();
        let previous = self.last_confirmed_word();
        for len in (1..=syllables.len()).rev() {
            let found = self
                .dict
                .lookup(&syllables[..len], LookupStrategy::FuzzyPartialPrefix);
            let ranked = self.decoder.rank(
                DecoderCtx {
                    hist: &self.dict.user_history,
                },
                previous.clone(),
                found,
            );
            for word in ranked {
                let Some(text) = self.string_table.get_text(word.wid) else {
                    continue;
                };
                let text = text.to_string();
                if seen.insert(text.clone()) {
                    entries.push(Entry {
                        text: text.clone(),
                        pieces: vec![(from..from + len, text)],
                    });
                }
            }
        }
        entries
    }
    /// 最後確認的詞，作為排序的前文。
    fn last_confirmed_word(&self) -> Vec<CompositeEntry> {
        self.instant
            .confirmed
            .last()
            .filter(|c| !c.is_symbol)
            .and_then(|c| self.string_table.get_wid(&c.text))
            .map(|wid| CompositeEntry {
                wid,
                hist_prob: f64::NEG_INFINITY,
                corr: CorrectionMarks::default(),
                user_pref: None,
            })
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Move, page_of, step};

    #[test]
    fn arrows_move_through_rows_and_pages() {
        // 整句一列；詞 11 個，每頁 6 個、每列 3 個：第一頁 1..=6，第二頁 7..=11
        let s = |cur, mv| step(cur, 11, 6, 3, mv);
        assert_eq!(1, s(0, Move::Down));
        assert_eq!(1, s(0, Move::Next));
        assert_eq!(0, s(0, Move::Prev));
        assert_eq!(0, s(2, Move::Up)); // 第一列往上回到整句
        assert_eq!(5, s(2, Move::Down));
        assert_eq!(8, s(5, Move::Down)); // 跨頁維持同一欄
        assert_eq!(5, s(8, Move::Up));
        assert_eq!(11, s(9, Move::Down)); // 最後一列只有兩個，停在最後一個
        assert_eq!(11, s(11, Move::Down));
        assert_eq!(11, s(11, Move::Next));
        assert_eq!(7, s(6, Move::Next));
        assert_eq!(7, s(3, Move::PageDown));
        assert_eq!(9, s(9, Move::PageDown)); // 已在最後一頁，不移動
        assert_eq!(0, s(9, Move::PageUp)); // 第一頁的第一個是整句
        assert_eq!(0, s(9, Move::Home));
        assert_eq!(0, page_of(6, 6));
        assert_eq!(1, page_of(7, 6));
    }

    #[test]
    fn zero_sizes_do_not_panic() {
        let moves = || {
            [
                Move::Prev,
                Move::Next,
                Move::Up,
                Move::Down,
                Move::PageUp,
                Move::PageDown,
                Move::Home,
            ]
        };
        for mv in moves() {
            assert_eq!(0, step(0, 0, 6, 3, mv));
        }
        for (zero, one) in moves().into_iter().zip(moves()) {
            assert_eq!(step(2, 4, 1, 1, one), step(2, 4, 0, 0, zero));
        }
        assert_eq!(page_of(3, 1), page_of(3, 0));
    }
}
