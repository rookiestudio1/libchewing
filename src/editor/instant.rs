//! 即時候選：組字區顯示注音，並隨時列出整句與開頭的詞供使用者逐詞確認。

use std::{collections::HashSet, ops::Range};

use super::{
    ConversionEngineKind, EditorKeyBehavior, LanguageMode, SharedState, Transition,
    zhuyin_layout::KeyBehavior,
};
use crate::{
    conversion::{Composition, ConvertCtx, DecoderCtx, Selection, SelectionKind, Symbol},
    dictionary::{CompositeEntry, LookupStrategy},
    input::{KeyState, KeyboardEvent, keysym::*},
    user::corrections::CorrectionMarks,
    zhuyin::{Syllable, SyllableVec},
};

/// 即時候選模式的畫面內容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstantView {
    /// 已確認的文字，加上以空格分隔的注音。
    pub preedit: String,
    /// `preedit` 中已確認部分的長度（位元組）。
    pub confirmed_len: usize,
    /// 目前這一頁的候選。`has_sentence` 為真時第 0 筆是整句。
    pub items: Vec<String>,
    /// 這一頁是否包含整句。
    pub has_sentence: bool,
    /// 反白在 `items` 中的位置。
    pub highlighted: usize,
    /// 目前的頁，從 0 起。
    pub page: usize,
    /// 總頁數，沒有候選時為 0。
    pub total_pages: usize,
}

/// 處理即時候選模式的按鍵。回傳 `None` 代表交給一般的處理。
///
/// 只由 `Entering` 呼叫。這個模式沒有自己的狀態，未完成的音節只看注音緩衝區。
pub(super) fn next(shared: &mut SharedState, ev: KeyboardEvent) -> Option<Transition> {
    if shared.com.is_empty() && shared.syl.is_empty() {
        return None;
    }
    let chinese = shared.options.language_mode == LanguageMode::Chinese;
    let behavior = match ev.ksym {
        SYM_LEFT => shared.move_highlight(Move::Prev),
        SYM_RIGHT => shared.move_highlight(Move::Next),
        SYM_UP => shared.move_highlight(Move::Up),
        SYM_DOWN => shared.move_highlight(Move::Down),
        SYM_PAGEUP => shared.move_highlight(Move::PageUp),
        SYM_PAGEDOWN => shared.move_highlight(Move::PageDown),
        SYM_HOME => shared.move_highlight(Move::Home),
        SYM_RETURN => shared.confirm_instant(),
        SYM_ESC => {
            shared.clear_instant();
            EditorKeyBehavior::Absorb
        }
        SYM_TAB | SYM_END | SYM_DELETE => EditorKeyBehavior::Absorb,
        SYM_SPACE
            if chinese
                && !(ev.is_state_on(KeyState::Shift)
                    && shared.options.enable_fullwidth_toggle_key) =>
        {
            shared.end_syllable()
        }
        _ if chinese && shared.is_zhuyin_key(ev) => shared.press_zhuyin(ev),
        _ => return None,
    };
    Some(Transition::Spin(behavior))
}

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
    /// 這個鍵在目前的鍵盤上是不是注音符號或聲調。
    fn is_zhuyin_key(&self, ev: KeyboardEvent) -> bool {
        let mut syl = self.syl.clone();
        syl.clear();
        !ev.has_modifiers() && syl.key_press(ev) != KeyBehavior::KeyError
    }
    fn press_zhuyin(&mut self, ev: KeyboardEvent) -> EditorKeyBehavior {
        match self.google_key_press(ev) {
            KeyBehavior::Absorb => EditorKeyBehavior::Absorb,
            KeyBehavior::Fuzzy(syl) => {
                self.com.insert(Symbol::from(syl));
                EditorKeyBehavior::Absorb
            }
            KeyBehavior::Commit if self.is_known_syllable(self.syl.read()) => {
                self.com.insert(Symbol::from(self.syl.read()));
                self.syl.clear();
                EditorKeyBehavior::Absorb
            }
            // 不成立的注音留在緩衝區讓使用者修改
            _ => EditorKeyBehavior::Bell,
        }
    }
    /// 以空白鍵結束音節。沒有未完成的音節時不做事，也不插入空格。
    fn end_syllable(&mut self) -> EditorKeyBehavior {
        if self.syl.is_empty() {
            return EditorKeyBehavior::Absorb;
        }
        match self.finish_syllable() {
            Some(syl) => {
                self.com.insert(Symbol::from(syl));
                EditorKeyBehavior::Absorb
            }
            None => EditorKeyBehavior::Bell,
        }
    }
    fn move_highlight(&mut self, mv: Move) -> EditorKeyBehavior {
        self.instant.highlight = step(
            self.instant.highlight,
            self.instant.entries.len().saturating_sub(1),
            self.options.candidates_per_page,
            self.options.candidates_per_row,
            mv,
        );
        EditorKeyBehavior::Absorb
    }
    fn clear_instant(&mut self) {
        self.com.clear();
        self.syl.clear();
        self.instant = InstantState::default();
    }
    fn confirmed_text(&self) -> String {
        let confirmed = &self.instant.confirmed;
        confirmed.iter().map(|c| &*c.text).collect()
    }
    /// 確認反白的候選。涵蓋全部內容時送出，否則留在組字區。
    ///
    /// 文字直接取自候選清單，不重新轉換，確保與畫面相同。
    pub(crate) fn confirm_instant(&mut self) -> EditorKeyBehavior {
        let from = self.instant.from();
        let Some(entry) = self.instant.entries.get(self.instant.highlight).cloned() else {
            if self.syl.is_empty() && from > 0 {
                return self.commit_text(self.confirmed_text());
            }
            return EditorKeyBehavior::Bell;
        };
        let end = entry.pieces.last().map_or(from, |(span, _)| span.end);
        let covers_pending = self.syl.is_empty() || end > self.com.len();
        if end >= self.com.len() && covers_pending {
            return self.commit_text(self.confirmed_text() + &entry.text);
        }
        for (span, text) in entry.pieces {
            let wid = self.string_table.intern(&text);
            self.com.select(Selection {
                start: span.start,
                end: span.end,
                wid,
                kind: SelectionKind::Manual,
            });
        }
        self.instant.confirmed.push(Confirmed {
            span: from..end,
            text: entry.text,
            is_symbol: false,
        });
        EditorKeyBehavior::Absorb
    }
    fn commit_text(&mut self, text: String) -> EditorKeyBehavior {
        self.clear_instant();
        self.commit_buffer = text;
        EditorKeyBehavior::Commit
    }
    /// 畫面內容。`selecting` 為真時正在選取符號，不提供候選。
    pub(crate) fn instant_view(&self, selecting: bool) -> InstantView {
        let mut preedit = self.confirmed_text();
        let confirmed_len = preedit.len();
        let mut after_syllable = false;
        let mut push = |text: &str, is_syllable: bool| {
            if after_syllable && is_syllable {
                preedit.push(' ');
            }
            preedit.push_str(text);
            after_syllable = is_syllable;
        };
        for sym in self.com.symbols().iter().skip(self.instant.from()) {
            match sym {
                Symbol::Syllable(syl) => push(&syl.to_string(), true),
                Symbol::Grapheme(text) => push(text, false),
            }
        }
        if !self.syl.is_empty() {
            push(&self.syl.read().to_string(), true);
        }
        let entries: &[Entry] = if selecting {
            &[]
        } else {
            &self.instant.entries
        };
        let per_page = self.options.candidates_per_page.max(1);
        let page = page_of(self.instant.highlight, per_page);
        let has_sentence = page == 0 && !entries.is_empty();
        let first = if page == 0 { 0 } else { page * per_page + 1 };
        let end = (page + 1) * per_page + 1;
        let items: Vec<String> = entries
            .iter()
            .take(end)
            .skip(first)
            .map(|e| e.text.clone())
            .collect();
        let total_pages = match entries.len() {
            0 => 0,
            len => (len - 1).div_ceil(per_page).max(1),
        };
        InstantView {
            preedit,
            confirmed_len,
            highlighted: self.instant.highlight - first,
            items,
            has_sentence,
            page,
            total_pages,
        }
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
