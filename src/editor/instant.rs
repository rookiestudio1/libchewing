//! 即時候選：組字區顯示注音，並隨時列出整句與開頭的詞供使用者逐詞確認。

use std::{
    collections::{BTreeSet, HashSet},
    ops::Range,
};

use bstr::ByteSlice;

use super::{
    CharacterForm, ConversionEngineKind, EditorKeyBehavior, LanguageMode, SharedState, Transition,
    instant_edit::EditState,
    instant_english::{Mixed, in_usual_case, is_english_word, is_letter},
    zhuyin_layout::KeyBehavior,
};
use crate::{
    conversion::{Composition, ConvertCtx, DecoderCtx, Selection, SelectionKind, Symbol},
    dictionary::{CompositeEntry, LookupStrategy, WordId},
    input::{KeyState, KeyboardEvent, keysym::*},
    user::corrections::CorrectionMarks,
    zhuyin::{Bopomofo, Syllable, SyllableVec},
};

/// 未確認的音節上限。超過時自動確認最前面的詞，避免轉換越來越慢。
const MAX_UNCONFIRMED: usize = 30;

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
    let chinese = shared.options.language_mode == LanguageMode::Chinese;
    let is_empty = shared.com.is_empty() && shared.syl.is_empty();
    if is_empty {
        // 其他程式可能記住了新的字
        shared.chosen_words.reload_if_changed();
    } else if let Some(behavior) = shared.press_edit_key(ev) {
        return Some(Transition::Spin(behavior));
    }
    if chinese {
        shared.remember_key(ev);
    }
    if let Some(behavior) = shared.press_english_letter(ev) {
        return Some(Transition::Spin(behavior));
    }
    if is_empty {
        return None;
    }
    let behavior = match ev.ksym {
        SYM_LEFT => shared.move_highlight(Move::Prev),
        SYM_RIGHT => shared.move_highlight(Move::Next),
        SYM_UP => shared.move_highlight(Move::Up),
        SYM_DOWN => shared.move_highlight(Move::Down),
        SYM_PAGEUP => shared.move_highlight(Move::PageUp),
        SYM_PAGEDOWN => shared.move_highlight(Move::PageDown),
        SYM_HOME => shared.move_highlight(Move::Home),
        SYM_END => shared.move_highlight(Move::End),
        SYM_RETURN => shared.confirm_instant(),
        SYM_ESC => {
            shared.clear_instant();
            EditorKeyBehavior::Absorb
        }
        SYM_BACKSPACE => shared.instant_backspace(),
        SYM_TAB | SYM_DELETE => EditorKeyBehavior::Absorb,
        _ if ev.ksym.is_digit() && ev.is_state_on(KeyState::Control) => match ev.ksym.to_digit() {
            Some(len @ 2..) => shared.learn_last(len as usize),
            _ => {
                shared.settle_syllable();
                return None;
            }
        },
        SYM_SPACE
            if chinese
                && !(ev.is_state_on(KeyState::Shift)
                    && shared.options.enable_fullwidth_toggle_key) =>
        {
            shared.end_syllable()
        }
        _ if chinese && shared.is_zhuyin_key(ev) => shared.press_zhuyin(ev),
        _ => {
            if ev.ksym.is_unicode() || ev.ksym.is_keypad() || ev.ksym == SYM_CAPSLOCK {
                shared.settle_syllable();
            }
            return None;
        }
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
    /// 最後一個候選，也就是注音原文。
    End,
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
        Move::End => words,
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
    /// 含英文時的組字內容，`pieces` 的位置以它為準。
    pub(super) mixed: Option<Mixed>,
    /// 原樣列出使用者打的注音，選取時直接送出。
    pub(crate) raw_zhuyin: bool,
}

#[derive(Debug, Default)]
pub(crate) struct InstantState {
    pub(crate) confirmed: Vec<Confirmed>,
    /// 第 0 筆為整句，其餘為開頭的詞。
    pub(crate) entries: Vec<Entry>,
    pub(crate) highlight: usize,
    /// 按空白鍵的位置，也就是當時組字區的長度。英文字不會跨過這些位置。
    pub(super) breaks: BTreeSet<usize>,
    computed_for: Option<Content>,
    /// 正在修改句子中間的詞。
    pub(super) edit: Option<EditState>,
    /// 換過詞之後，組字區開頭有多長的內容不再重新判斷是中文還是英文。沒換過時為 0。
    pub(super) locked: usize,
}

/// 決定候選的內容，沒有改變就不需要重新計算。
///
/// `symbols` 包含未完成的音節，所以只是結束音節時候選與反白都不變。
#[derive(Debug, PartialEq)]
struct Content {
    symbols: Vec<Symbol>,
    selections: Vec<Selection>,
    from: usize,
    breaks: BTreeSet<usize>,
    form: CharacterForm,
    /// 不成立的注音不在 `symbols` 中，但注音原文的候選會用到。
    pending: Syllable,
}

impl InstantState {
    /// 第一個未確認的位置。
    pub(crate) fn from(&self) -> usize {
        self.confirmed.last().map_or(0, |c| c.span.end)
    }
    /// 第一個仍要判斷是中文還是英文的位置。
    pub(super) fn undecided_from(&self) -> usize {
        self.from().max(self.locked)
    }
    /// 第一個候選是否含有英文。
    pub(super) fn shows_english(&self) -> bool {
        self.entries.first().is_some_and(|it| it.mixed.is_some())
    }
    /// 整句的候選。只有注音原文時沒有整句。
    pub(super) fn sentence(&self) -> Option<&Entry> {
        self.entries.first().filter(|it| !it.raw_zhuyin)
    }
}

impl SharedState {
    /// 即時候選模式是否有作用。
    pub(crate) fn instant_active(&self) -> bool {
        self.options.instant_candidates
            && self.syl.supports_toneless()
            && self.options.conversion_engine == ConversionEngineKind::FuzzyChewingEngine
    }
    /// 這個鍵在目前的鍵盤上是不是注音符號或聲調。
    fn is_zhuyin_key(&self, ev: KeyboardEvent) -> bool {
        let mut syl = self.syl.clone();
        syl.clear();
        !ev.has_modifiers() && syl.key_press(ev) != KeyBehavior::KeyError
    }
    fn press_zhuyin(&mut self, ev: KeyboardEvent) -> EditorKeyBehavior {
        match self.toneless_key_press(ev) {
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
        if !self.syl.is_empty() {
            let Some(syl) = self.finish_syllable() else {
                return EditorKeyBehavior::Bell;
            };
            self.com.insert(Symbol::from(syl));
        }
        self.instant.breaks.insert(self.com.len());
        EditorKeyBehavior::Absorb
    }
    /// 輸入其他內容之前結束未完成的音節。不成立時把注音符號當成文字留下。
    pub(crate) fn settle_syllable(&mut self) {
        let syl = self.syl.read();
        self.syl.clear();
        if self.is_known_syllable(syl) {
            self.com.insert(Symbol::from(syl));
        } else {
            for ch in syl.to_string().chars() {
                self.insert_grapheme(ch);
            }
        }
    }
    /// 依序刪除未完成的音節、取回最後一個音節修改，或復原最後一次確認。
    fn instant_backspace(&mut self) -> EditorKeyBehavior {
        if !self.syl.is_empty() {
            self.syl.remove_last();
            if self.syl.is_empty() {
                self.rejoin_split_syllable();
            }
        } else if self.com.len() > self.instant.from() {
            self.unlock_last();
            let last = self.com.symbol_at(self.com.len() - 1);
            self.com.remove_before_cursor();
            if let Some(syl) = last.and_then(|sym| sym.to_syllable())
                && self.syl.load(syl)
            {
                self.syl.remove_last();
            }
        } else if let Some(last) = self.instant.confirmed.pop() {
            self.instant.locked = self.instant.locked.min(last.span.start);
            if last.is_symbol {
                self.com.remove_before_cursor();
            } else {
                self.com.remove_selections(last.span);
                self.restore_typed_keys();
            }
        }
        let len = self.com.len();
        self.instant.breaks.retain(|at| *at <= len);
        self.instant.locked = self.instant.locked.min(len);
        EditorKeyBehavior::Absorb
    }
    /// 把自動切開的前一個音節接回注音緩衝區，讓使用者改打後面的注音時能合成同一個音。
    ///
    /// 例如打錯成 ㄅㄧㄜ 時會自動切成 ㄅㄧ 與 ㄜ，刪掉 ㄜ 再打 ㄠ 應該得到 ㄅㄧㄠ。
    /// 以空白鍵或聲調結束的音節是使用者自己結束的，不接回。
    fn rejoin_split_syllable(&mut self) {
        let len = self.com.len();
        if len <= self.instant.undecided_from() || self.instant.breaks.contains(&len) {
            return;
        }
        let Some(syl) = self.com.symbol_at(len - 1).and_then(|sym| sym.to_syllable()) else {
            return;
        };
        if !syl.has_tone() && self.syl.load(syl) {
            self.com.remove_before_cursor();
        }
    }
    /// 把最後 `len` 個字加入自訂詞，不受加詞方向影響，因為游標固定在最後。
    fn learn_last(&mut self, len: usize) -> EditorKeyBehavior {
        self.settle_syllable();
        self.refresh_instant();
        let Some((syllables, phrase)) = self.last_characters(len) else {
            "加詞失敗：字數不符或夾雜符號".clone_into(&mut self.notice_buffer);
            return EditorKeyBehavior::Bell;
        };
        let syllables: Vec<_> = syllables
            .iter()
            .zip(phrase.as_bytes().graphemes())
            .map(|(syl, ch)| self.complete_reading(*syl, ch))
            .collect();
        let wid = self.string_table.intern(&phrase);
        let known = self
            .dict
            .user_dict
            .lookup(&syllables, LookupStrategy::Standard);
        if known.iter().any(|(it, _)| *it == wid) {
            self.notice_buffer = format!("已有：{phrase}");
            return EditorKeyBehavior::Bell;
        }
        if self.learn_phrase(&syllables, &phrase).is_err() {
            "加詞失敗：字數不符或夾雜符號".clone_into(&mut self.notice_buffer);
            return EditorKeyBehavior::Bell;
        }
        self.notice_buffer = format!("加入：{phrase}");
        // 固定剛加入的用字。跨過已確認的位置時逐字固定，詞界才不會重疊
        let end = self.com.len();
        let start = end - len;
        let from = self.instant.from();
        if start >= from {
            self.fix_text(start..end, &phrase);
        } else {
            for (at, ch) in (start..end).zip(phrase.as_bytes().graphemes()) {
                if at >= from {
                    self.fix_text(at..at + 1, ch);
                }
            }
        }
        EditorKeyBehavior::Absorb
    }
    pub(super) fn fix_text(&mut self, span: Range<usize>, text: &str) {
        let wid = self.string_table.intern(text);
        self.com.select(Selection {
            start: span.start,
            end: span.end,
            wid,
            kind: SelectionKind::Manual,
        });
    }
    /// 最後 `len` 個音節與目前顯示的字。夾雜符號，或字與音節無法一一對應時回傳 `None`。
    fn last_characters(&self, len: usize) -> Option<(Vec<Syllable>, String)> {
        let start = self.com.len().checked_sub(len)?;
        let syllables = self.com.symbols()[start..]
            .iter()
            .map(Symbol::to_syllable)
            .collect::<Option<Vec<_>>>()?;
        if self.instant.shows_english() {
            return None;
        }
        let confirmed = &self.instant.confirmed;
        let confirmed = confirmed.iter().map(|c| (&c.span, &*c.text));
        let sentence = self.instant.sentence().into_iter();
        let sentence = sentence.flat_map(|e| e.pieces.iter().map(|(span, text)| (span, &**text)));
        let mut phrase = String::new();
        for (span, text) in confirmed.chain(sentence) {
            if span.end <= start {
                continue;
            }
            let chars: Vec<_> = text.as_bytes().graphemes().collect();
            if chars.len() != span.len() {
                return None;
            }
            phrase.extend(chars.into_iter().skip(start.saturating_sub(span.start)));
        }
        (phrase.as_bytes().graphemes().count() == len).then_some((syllables, phrase))
    }
    /// 把只打了一部分的音節補成這個字的完整讀音，之後打完整注音時才找得到。
    ///
    /// 沒有聲調可能是省略，也可能是一聲。有多種讀音符合時無法判斷，維持原樣。
    fn complete_reading(&self, syl: Syllable, ch: &str) -> Syllable {
        let Some(wid) = self.string_table.get_wid(ch) else {
            return syl;
        };
        if syl.has_tone() {
            return syl;
        }
        let with = |bases: Vec<Syllable>, parts: &[Bopomofo]| -> Vec<Syllable> {
            let mut out = bases.clone();
            for base in bases {
                out.extend(parts.iter().map(|part| {
                    let mut syl = base;
                    syl.update(*part);
                    syl
                }));
            }
            out
        };
        let mut bases = vec![syl];
        if !syl.has_medial() && !syl.has_rime() {
            bases = with(bases, &[Bopomofo::I, Bopomofo::U, Bopomofo::IU]);
        }
        if !syl.has_rime() {
            bases = with(
                bases,
                &[
                    Bopomofo::A,
                    Bopomofo::O,
                    Bopomofo::E,
                    Bopomofo::EH,
                    Bopomofo::AI,
                    Bopomofo::EI,
                    Bopomofo::AU,
                    Bopomofo::OU,
                    Bopomofo::AN,
                    Bopomofo::EN,
                    Bopomofo::ANG,
                    Bopomofo::ENG,
                    Bopomofo::ER,
                ],
            );
        }
        bases = with(
            bases,
            &[
                Bopomofo::TONE2,
                Bopomofo::TONE3,
                Bopomofo::TONE4,
                Bopomofo::TONE5,
            ],
        );
        let mut readings = bases.into_iter().filter(|reading| {
            self.dict
                .lookup(&[*reading], LookupStrategy::Standard)
                .iter()
                .any(|entry| entry.wid == wid)
        });
        match (readings.next(), readings.next()) {
            (Some(reading), None) => reading,
            _ => syl,
        }
    }
    pub(super) fn move_highlight(&mut self, mv: Move) -> EditorKeyBehavior {
        let (highlight, entries) = match &mut self.instant.edit {
            Some(edit) => (&mut edit.highlight, &edit.entries),
            None => (&mut self.instant.highlight, &self.instant.entries),
        };
        *highlight = step(
            *highlight,
            entries.len().saturating_sub(1),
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
    pub(super) fn confirmed_text(&self) -> String {
        let confirmed = &self.instant.confirmed;
        confirmed.iter().map(|c| &*c.text).collect()
    }
    /// 確認反白的候選。涵蓋全部內容時送出，否則留在組字區。
    ///
    /// 文字直接取自候選清單，不重新轉換，確保與畫面相同。
    pub(crate) fn confirm_instant(&mut self) -> EditorKeyBehavior {
        let from = self.instant.from();
        let Some(entry) = self.instant.entries.get(self.instant.highlight).cloned() else {
            // 後面還有內容時不可只送出前半段
            if self.syl.is_empty() && from > 0 && from == self.com.len() {
                return self.commit_text(self.confirmed_text());
            }
            return EditorKeyBehavior::Bell;
        };
        // 注音原文涵蓋全部內容，而且不學習任何東西
        if entry.raw_zhuyin {
            return self.commit_text(self.confirmed_text() + &entry.text);
        }
        self.learn_english(&entry);
        if let Some(mixed) = &entry.mixed {
            return self.confirm_mixed(mixed, entry.pieces.clone(), entry.text.clone());
        }
        let end = entry.pieces.last().map_or(from, |(span, _)| span.end);
        let covers_pending = self.syl.is_empty() || end > self.com.len();
        if end >= self.com.len() && covers_pending {
            return self.commit_text(self.confirmed_text() + &entry.text);
        }
        self.confirm_pieces(entry.pieces, entry.text);
        EditorKeyBehavior::Absorb
    }
    pub(super) fn confirm_pieces(&mut self, pieces: Vec<(Range<usize>, String)>, text: String) {
        let from = self.instant.from();
        let end = pieces.last().map_or(from, |(span, _)| span.end);
        for (span, text) in pieces {
            self.fix_text(span, &text);
        }
        self.instant.confirmed.push(Confirmed {
            span: from..end,
            text,
            is_symbol: false,
        });
    }
    /// 按鍵處理完後更新候選，並處理過長的內容。
    pub(crate) fn settle_instant(&mut self) {
        // 這個模式只在最後面輸入
        self.com.move_cursor_to_end();
        self.refresh_instant();
        while self.unconfirmed_syllables() > MAX_UNCONFIRMED {
            self.apply_mixed_sentence();
            let Some((span, text)) = self
                .instant
                .entries
                .first()
                .and_then(|sentence| sentence.pieces.first())
                .filter(|(span, _)| span.end <= self.com.len())
                .cloned()
            else {
                break;
            };
            self.confirm_pieces(vec![(span, text.clone())], text);
            self.restore_typed_keys();
            self.refresh_instant();
        }
        if self.last_key_behavior == EditorKeyBehavior::Absorb {
            self.send_overflow();
        }
    }
    fn unconfirmed_syllables(&self) -> usize {
        let rest = self.com.symbols().iter().skip(self.instant.from());
        rest.filter(|sym| sym.is_syllable()).count() + usize::from(!self.syl.is_empty())
    }
    /// 組字區過長時，從最前面送出已確認的詞。
    fn send_overflow(&mut self) {
        let mut excess = self
            .com
            .len()
            .saturating_sub(self.options.auto_commit_threshold);
        let mut text = String::new();
        let mut sent = 0;
        while excess > 0 && !self.instant.confirmed.is_empty() {
            let first = self.instant.confirmed.remove(0);
            excess = excess.saturating_sub(first.span.len());
            sent += first.span.len();
            text.push_str(&first.text);
        }
        if sent == 0 {
            return;
        }
        self.com.remove_front(sent);
        self.instant.locked = self.instant.locked.saturating_sub(sent);
        let breaks = std::mem::take(&mut self.instant.breaks);
        self.instant.breaks = breaks
            .iter()
            .filter_map(|at| at.checked_sub(sent))
            .collect();
        for confirmed in &mut self.instant.confirmed {
            confirmed.span = confirmed.span.start - sent..confirmed.span.end - sent;
        }
        self.commit_buffer = text;
        self.last_key_behavior = EditorKeyBehavior::Commit;
        self.refresh_instant();
    }
    /// 立即結束組字時應該留下的文字：已確認的詞、整句與不成立的注音。
    pub(crate) fn instant_final_text(&self) -> Option<String> {
        let mut text = self.confirmed_text();
        if let Some(sentence) = self.instant.sentence() {
            text.push_str(&sentence.text);
        }
        let pending = self.syl.read();
        if !self.is_known_syllable(pending) {
            text.push_str(&pending.to_string());
        }
        (!text.is_empty()).then_some(text)
    }
    pub(crate) fn commit_text(&mut self, text: String) -> EditorKeyBehavior {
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
        let mixed = self
            .instant
            .entries
            .first()
            .and_then(|it| it.mixed.as_ref());
        let unconfirmed = match mixed {
            Some(mixed) => &mixed.symbols,
            None => &self.com.symbols()[self.instant.from()..],
        };
        for sym in unconfirmed {
            match sym {
                Symbol::Syllable(syl) => push(&syl.to_string(), true),
                Symbol::Grapheme(text) => push(&in_usual_case(text), false),
            }
        }
        // 含英文的內容已經包含未完成的音節，除非它不成立
        let pending = self.syl.read();
        if !pending.is_empty() && (mixed.is_none() || !self.is_known_syllable(pending)) {
            push(&pending.to_string(), true);
        }
        let (highlight, entries) = match &self.instant.edit {
            Some(edit) => (edit.highlight, &edit.entries[..]),
            None => (self.instant.highlight, &self.instant.entries[..]),
        };
        let entries = if selecting { &[] } else { entries };
        let per_page = self.options.candidates_per_page.max(1);
        let page = page_of(highlight, per_page);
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
            highlighted: highlight - first,
            items,
            has_sentence,
            page,
            total_pages,
        }
    }
    /// 內容有變時重新計算候選，並把反白移回第一個。
    pub(crate) fn refresh_instant(&mut self) {
        self.confirm_leading_symbols();
        let full = self.with_pending_syllable();
        let content = Content {
            symbols: full.symbols().to_vec(),
            selections: full.selections().to_vec(),
            from: self.instant.from(),
            breaks: self.instant.breaks.clone(),
            form: self.options.character_form,
            pending: self.syl.read(),
        };
        let before = self.instant.computed_for.as_ref();
        if before == Some(&content) {
            return;
        }
        let same_symbols = before.is_some_and(|before| {
            before.symbols == content.symbols
                && before.selections == content.selections
                && before.from == content.from
        });
        let mut entries = self.compute_entries(&full, content.from);
        self.english_entries(&full, content.from, entries.first())
            .merge_into(&mut entries, self.options.candidates_per_page);
        // 即使有文字相同的詞也附加，End 才一定落在注音原文，其他候選的順序也不變
        entries.extend(self.raw_zhuyin_entry(content.from));
        let texts = |entries: &[Entry]| entries.iter().map(|e| e.text.clone()).collect::<Vec<_>>();
        // 只是按了空白鍵而候選沒有改變時，反白也不變
        if !same_symbols || texts(&entries) != texts(&self.instant.entries) {
            self.instant.highlight = 0;
        }
        self.instant.entries = entries;
        self.instant.edit = None;
        self.instant.computed_for = Some(content);
    }
    /// 原樣列出未確認的注音，音節之間不留空格。沒有任何注音時為 `None`。
    ///
    /// 以組字區的原始內容為準，不用含英文的候選；不成立的注音也列出。
    fn raw_zhuyin_entry(&self, from: usize) -> Option<Entry> {
        let unconfirmed = &self.com.symbols()[from..];
        let pending = self.syl.read();
        let has_syllable = unconfirmed.iter().any(|sym| sym.is_syllable());
        if !has_syllable && pending.is_empty() {
            return None;
        }
        let mut text = String::new();
        for sym in unconfirmed {
            match sym {
                Symbol::Syllable(syl) => text.push_str(&syl.to_string()),
                Symbol::Grapheme(g) => text.push_str(&in_usual_case(g)),
            }
        }
        if !pending.is_empty() {
            text.push_str(&pending.to_string());
        }
        let end = self.com.len() + usize::from(self.is_known_syllable(pending));
        Some(Entry {
            pieces: vec![(from..end, text.clone())],
            text,
            mixed: None,
            raw_zhuyin: true,
        })
    }
    /// 未確認內容最前面的標點沒有其他選擇，直接視為已確認。
    ///
    /// 英文字母可能與後面的按鍵組成一個字，不在此列。
    fn confirm_leading_symbols(&mut self) {
        loop {
            let from = self.instant.from();
            let symbol = self.com.symbol_at(from);
            if self.syl.supports_english() && symbol.as_ref().is_some_and(is_letter) {
                break;
            }
            let Some(text) = symbol.and_then(|sym| sym.to_char()) else {
                break;
            };
            // 換詞後留下的英文字與確認過的相同，復原時要變回按鍵
            let is_word = from < self.instant.locked && is_english_word(&text);
            self.instant.confirmed.push(Confirmed {
                span: from..from + 1,
                text: if is_word { in_usual_case(&text) } else { text },
                is_symbol: !is_word,
            });
        }
    }
    /// 組字區加上未完成的音節。不成立的音節不加入。
    pub(super) fn with_pending_syllable(&self) -> Composition {
        let mut full = self.com.to_composition();
        let pending = self.syl.read();
        if self.is_known_syllable(pending) {
            full.push(Symbol::from(pending));
        }
        full
    }
    /// 最好的轉換結果中，從 `from` 開始的詞與位置。
    pub(super) fn convert_from(
        &self,
        com: &Composition,
        from: usize,
    ) -> Vec<(Range<usize>, String)> {
        let ctx = ConvertCtx {
            dict: &self.dict,
            string_table: &self.string_table,
        };
        // 已確認的詞在組字區中有選字，詞界不會跨過 `from`
        self.conv
            .convert(ctx, com)
            .into_iter()
            .next()
            .map(|best| best.intervals)
            .unwrap_or_default()
            .into_iter()
            .filter(|it| it.src.start >= from)
            // 英文字以正確的大小寫顯示
            .map(|it| (it.src.to_range(), in_usual_case(&it.text)))
            .collect()
    }
    fn compute_entries(&self, full: &Composition, from: usize) -> Vec<Entry> {
        if from >= full.len() {
            return vec![];
        }
        let pieces = self.convert_from(full, from);
        if pieces.is_empty() {
            return vec![];
        }
        let sentence = Entry {
            text: pieces.iter().map(|(_, text)| &**text).collect(),
            pieces,
            mixed: None,
            raw_zhuyin: false,
        };
        let mut seen = HashSet::from([sentence.text.clone()]);
        let mut entries = vec![sentence];
        // 「T恤」的字母與後面的詞一起確認
        let unconfirmed = &full.symbols()[from..];
        let letters = unconfirmed.iter().take_while(|sym| is_letter(sym)).count();
        let prefix: Vec<_> = (from..)
            .zip(&unconfirmed[..letters])
            .filter_map(|(at, sym)| Some((at..at + 1, sym.to_char()?)))
            .collect();
        let start = from + letters;
        let syllables: Vec<Syllable> = unconfirmed[letters..]
            .iter()
            .map_while(Symbol::to_syllable)
            .take(SyllableVec::MAX_LEN)
            .collect();
        for (len, text) in self.words_from(&syllables, self.last_confirmed_word()) {
            let mut pieces = prefix.clone();
            pieces.push((start..start + len, text));
            let text: String = pieces.iter().map(|(_, text)| &**text).collect();
            if seen.insert(text.clone()) {
                entries.push(Entry {
                    text,
                    pieces,
                    mixed: None,
                    raw_zhuyin: false,
                });
            }
        }
        entries
    }
    /// 從第一個音節開始的詞與音節數，由長到短，可能有重複的文字。`previous` 為排序的前文。
    pub(super) fn words_from(
        &self,
        syllables: &[Syllable],
        previous: Vec<CompositeEntry>,
    ) -> Vec<(usize, String)> {
        let mut words = vec![];
        for len in (1..=syllables.len()).rev() {
            let rank = |found| {
                let ctx = DecoderCtx {
                    hist: &self.dict.user_history,
                };
                self.decoder.rank(ctx, previous.clone(), vec![], found)
            };
            // 完整符合的詞優先，其次才是注音還沒打完的詞
            let complete = self.dict.lookup_complete(&syllables[..len]);
            let found = self
                .dict
                .lookup(&syllables[..len], LookupStrategy::FuzzyPartialPrefix);
            for word in complete.into_iter().chain([found]).flat_map(rank) {
                if let Some(text) = self.string_table.get_text(word.wid) {
                    words.push((len, text.to_string()));
                }
            }
        }
        words
    }
    /// 最後確認的詞，作為排序的前文。還沒有確認任何詞時是句首。
    pub(super) fn last_confirmed_word(&self) -> Vec<CompositeEntry> {
        if self.instant.confirmed.is_empty() {
            return vec![CompositeEntry {
                wid: WordId::BOS,
                ..Default::default()
            }];
        }
        self.instant
            .confirmed
            .last()
            .filter(|c| !c.is_symbol)
            .map(|c| self.as_context(&c.text))
            .unwrap_or_default()
    }
    /// 以一個詞作為排序的前文，不在字串表中時沒有前文。
    pub(super) fn as_context(&self, text: &str) -> Vec<CompositeEntry> {
        self.string_table
            .get_wid(text)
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
        assert_eq!(11, s(3, Move::End));
        assert_eq!(11, s(11, Move::End));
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
                Move::End,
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
