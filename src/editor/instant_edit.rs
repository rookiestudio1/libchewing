//! 即時候選模式中修改句子中間的詞。
//!
//! 修改期間有自己的候選與反白，原本的候選不動，所以組字被中斷時仍能取得沒有標記的整句。

use std::collections::HashSet;

use bstr::ByteSlice;

use super::{
    EditorKeyBehavior, SharedState,
    instant::{Entry, Move},
    instant_english::is_space,
};
use crate::{
    conversion::Symbol,
    dictionary::CompositeEntry,
    input::{KeyState, KeyboardEvent, keysym::*},
    zhuyin::{Syllable, SyllableVec},
};

/// 正在修改的位置與候選。
#[derive(Debug)]
pub(super) struct EditState {
    /// 目前的字，以 [SharedState::shown_symbols] 的索引表示。
    pub(super) at: usize,
    /// 第 0 筆為標出目前位置的整句，其餘為從目前的字開始的詞。
    pub(super) entries: Vec<Entry>,
    pub(super) highlight: usize,
}

impl SharedState {
    /// 處理修改相關的按鍵。回傳 `None` 代表照平常處理。
    pub(super) fn press_edit_key(&mut self, ev: KeyboardEvent) -> Option<EditorKeyBehavior> {
        let only_control = ev.is_state_on(KeyState::Control)
            && !ev.is_state_on(KeyState::Shift)
            && !ev.is_state_on(KeyState::Alt);
        match ev.ksym {
            SYM_LEFT if only_control => {
                self.edit_previous();
                return Some(EditorKeyBehavior::Absorb);
            }
            SYM_RIGHT if only_control => {
                self.edit_next();
                return Some(EditorKeyBehavior::Absorb);
            }
            _ => {}
        }
        self.instant.edit.as_ref()?;
        let behavior = match ev.ksym {
            // 只按下修飾鍵，還不知道要做什麼
            SYM_LEFTSHIFT | SYM_RIGHTSHIFT | SYM_LEFTCTRL | SYM_RIGHTCTRL | SYM_LEFTALT
            | SYM_RIGHTALT | SYM_LEFTMETA | SYM_RIGHTMETA => EditorKeyBehavior::Absorb,
            SYM_LEFT => self.move_highlight(Move::Prev),
            SYM_RIGHT => self.move_highlight(Move::Next),
            SYM_UP => self.move_highlight(Move::Up),
            SYM_DOWN => self.move_highlight(Move::Down),
            SYM_PAGEUP => self.move_highlight(Move::PageUp),
            SYM_PAGEDOWN => self.move_highlight(Move::PageDown),
            SYM_HOME => self.move_highlight(Move::Home),
            SYM_END => self.move_highlight(Move::End),
            SYM_RETURN => self.replace_word(),
            SYM_ESC | SYM_BACKSPACE | SYM_TAB | SYM_DELETE => {
                self.instant.edit = None;
                EditorKeyBehavior::Absorb
            }
            _ => {
                self.instant.edit = None;
                return None;
            }
        };
        Some(behavior)
    }
    /// 換成反白的詞並結束修改。反白在整句時不改變內容。
    ///
    /// 其他詞也固定成畫面上的字，才不會跟著改變。最後一個詞可能還沒打完，所以不固定。
    pub(super) fn replace_word(&mut self) -> EditorKeyBehavior {
        let chosen = self.instant.edit.take().and_then(|mut edit| {
            (edit.highlight > 0).then(|| edit.entries.swap_remove(edit.highlight).pieces)
        });
        let chosen = chosen.and_then(|pieces| pieces.into_iter().next());
        let (Some((range, word)), Some(sentence)) = (chosen, self.instant.sentence()) else {
            return EditorKeyBehavior::Absorb;
        };
        let pieces = sentence.pieces.clone();
        let symbols = self.shown_symbols();
        // 讓組字區的位置與畫面上的整句一致
        self.apply_mixed_sentence();
        if range.end > self.com.len() {
            self.settle_syllable();
        }
        let last = pieces.len() - 1;
        let last_span = pieces[last].0.clone();
        for (i, (span, text)) in pieces.into_iter().enumerate() {
            if !symbols[span.clone()].iter().any(Symbol::is_syllable) {
                continue;
            }
            if span.end <= range.start || range.end <= span.start {
                if i != last {
                    self.fix_text(span, &text);
                }
                continue;
            }
            // 只換掉這個詞的一部分，剩下的字維持原樣
            let chars: Vec<_> = text.as_bytes().graphemes().collect();
            if chars.len() != span.len() {
                continue;
            }
            for (at, ch) in span.zip(chars) {
                // 還沒打完的音節不在組字區，無法固定
                if !range.contains(&at) && at < self.com.len() {
                    self.fix_text(at..at + 1, ch);
                }
            }
        }
        let locked = if last_span.start < range.end {
            self.com.len()
        } else {
            self.before_word_space(last_span.start)
        };
        self.fix_text(range, &word);
        self.instant.locked = self.instant.locked.max(locked);
        // 最後的英文字可能還沒打完
        self.restore_typed_keys();
        EditorKeyBehavior::Absorb
    }
    /// 刪除最後一個符號之前，讓它可以重新判斷。英文字變回按鍵，才能逐一刪除。
    pub(super) fn unlock_last(&mut self) {
        if self.com.len() <= self.instant.locked {
            self.instant.locked = self.before_word_space(self.com.len() - 1);
            self.restore_typed_keys();
        }
    }
    /// `at` 之前若是兩個英文字之間的空格，回傳空格的位置。
    ///
    /// 空格要與後面的字一起還原成按過空白鍵的位置，才能依前一個英文字判斷後面是不是英文。
    fn before_word_space(&self, at: usize) -> usize {
        let space = at.checked_sub(1).filter(|space| {
            self.instant.breaks.contains(space)
                && self.com.symbol_at(*space).as_ref().is_some_and(is_space)
        });
        space.unwrap_or(at)
    }
    /// 移到前一個可以修改的字。還沒開始修改時從最後一個字開始，沒有前一個時停在原處。
    fn edit_previous(&mut self) {
        let symbols = self.shown_symbols();
        let end = self.instant.edit.as_ref().map_or(symbols.len(), |it| it.at);
        let from = self.instant.from();
        if let Some(at) = (from..end).rev().find(|at| symbols[*at].is_syllable()) {
            self.edit_at(&symbols, at);
        }
    }
    /// 移到後一個可以修改的字，沒有時結束修改。
    fn edit_next(&mut self) {
        let Some(edit) = self.instant.edit.take() else {
            return;
        };
        let symbols = self.shown_symbols();
        let next = (edit.at + 1..symbols.len()).find(|at| symbols[*at].is_syllable());
        if let Some(at) = next {
            self.edit_at(&symbols, at);
        }
    }
    fn edit_at(&mut self, symbols: &[Symbol], at: usize) {
        let Some(sentence) = self.instant.sentence() else {
            return;
        };
        let mut entries = vec![marked_sentence(sentence, at)];
        let syllables: Vec<_> = symbols[at..]
            .iter()
            .map_while(Symbol::to_syllable)
            .take(SyllableVec::MAX_LEN)
            .collect();
        let previous = self.word_before(sentence, symbols, at);
        entries.extend(self.edit_words(&syllables, previous, at));
        self.instant.edit = Some(EditState {
            at,
            highlight: usize::from(entries.len() > 1),
            entries,
        });
        // 結束修改後回到整句
        self.instant.highlight = 0;
    }
    fn edit_words(
        &self,
        syllables: &[Syllable],
        previous: Vec<CompositeEntry>,
        at: usize,
    ) -> Vec<Entry> {
        let mut seen = HashSet::new();
        self.words_from(syllables, previous)
            .into_iter()
            .filter(|(_, text)| seen.insert(text.clone()))
            .map(|(len, text)| Entry {
                pieces: vec![(at..at + len, text.clone())],
                text,
                mixed: None,
                raw_zhuyin: false,
            })
            .collect()
    }
    /// 目前位置之前的詞，作為排序的前文。目前位置在詞的中間時為前一個字。
    fn word_before(&self, sentence: &Entry, symbols: &[Symbol], at: usize) -> Vec<CompositeEntry> {
        if at == self.instant.from() {
            return self.last_confirmed_word();
        }
        if !symbols[at - 1].is_syllable() {
            return vec![];
        }
        let mut pieces = sentence.pieces.iter();
        let Some((span, text)) = pieces.find(|(span, _)| span.contains(&(at - 1))) else {
            return vec![];
        };
        if span.end == at {
            return self.as_context(text);
        }
        let ch = text.as_bytes().graphemes().nth(at - 1 - span.start);
        ch.map(|ch| self.as_context(ch)).unwrap_or_default()
    }
    /// 畫面上整句的全部符號，包含未完成的音節。整句含英文時，一個英文字是一個符號。
    pub(super) fn shown_symbols(&self) -> Vec<Symbol> {
        match self.instant.sentence().and_then(|it| it.mixed.as_ref()) {
            Some(mixed) => {
                let confirmed = &self.com.symbols()[..self.instant.from()];
                [confirmed, &mixed.symbols].concat()
            }
            None => self.with_pending_syllable().symbols().to_vec(),
        }
    }
}

/// 在整句中標出位置 `at` 的字。字與音節無法一一對應時標出整個詞。
fn marked_sentence(sentence: &Entry, at: usize) -> Entry {
    let mut out = String::new();
    for (span, text) in &sentence.pieces {
        let chars: Vec<_> = text.as_bytes().graphemes().collect();
        if !span.contains(&at) {
            out.push_str(text);
        } else if chars.len() != span.len() {
            out.push_str(&format!("[{text}]"));
        } else {
            for (i, ch) in (span.start..).zip(chars) {
                if i == at {
                    out.push_str(&format!("[{ch}]"));
                } else {
                    out.push_str(ch);
                }
            }
        }
    }
    Entry {
        text: out,
        ..sentence.clone()
    }
}
