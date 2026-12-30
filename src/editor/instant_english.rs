//! 即時候選模式中的英文。
//!
//! 組字區一律以注音保存，英文只是相同按鍵的另一種讀法。同一個音節內的順序固定，
//! 所以可以由注音還原使用者打的字母，再決定哪些部分應該當成英文。

use std::{collections::BTreeSet, ops::Range};

use super::{
    CharacterForm, EditorKeyBehavior, LanguageMode, SharedState, english,
    english_split::{Cell, Chinese, Lexicon, split, whole_word},
    instant::Entry,
    press_toneless,
    zhuyin_layout::KeyBehavior,
};
use crate::{
    conversion::{Composition, Symbol, full_width_symbol_input},
    input::{KeyState, KeyboardEvent},
    user::ChosenWords,
    zhuyin::{Bopomofo, Syllable},
};

/// 一格的來源，用來重新組成音節。
#[derive(Debug, Clone)]
enum Source {
    Key(KeyboardEvent),
    Symbol(Symbol),
}

/// 組字區中的一段內容還原成使用者的按鍵。
#[derive(Debug, Default)]
pub(super) struct Typed {
    cells: Vec<Cell>,
    sources: Vec<Source>,
    /// 原本每個符號開始的位置。沒有被英文切開的音節要維持原樣。
    starts: BTreeSet<usize>,
    /// 按空白鍵之後第一格的位置。
    breaks: BTreeSet<usize>,
    /// 前一個已確認的內容是否以英文結尾。
    after_english: bool,
}

/// 還原後的按鍵當成中文時的樣子。
struct ChineseReading<'a> {
    shared: &'a SharedState,
    typed: &'a Typed,
    /// 中文整句中每個詞的範圍。
    words: Vec<Range<usize>>,
}

impl Chinese for ChineseReading<'_> {
    fn is_single_word(&self, range: Range<usize>) -> bool {
        let mut com = Composition::new();
        for symbol in self.shared.mix(&self.typed.slice(range), &[]).symbols {
            com.push(symbol);
        }
        self.shared.convert_from(&com, 0).len() == 1
    }
    fn is_complete(&self, range: Range<usize>) -> bool {
        let mixed = self.shared.mix(&self.typed.slice(range), &[]);
        mixed.symbols.iter().all(|symbol| {
            let syl = symbol.to_syllable();
            syl.is_some_and(|syl| syl.has_medial() || syl.has_rime())
        })
    }
    fn is_inside_word(&self, range: &Range<usize>) -> bool {
        let covers = |it: &Range<usize>| it.start <= range.start && range.end <= it.end;
        self.words.iter().any(covers)
    }
}

/// 聲調與其他注音鍵顯示為 `#`，文字符號顯示為原本的文字。
#[cfg(test)]
impl std::fmt::Display for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (cell, source) in self.cells.iter().zip(&self.sources) {
            match (cell, source) {
                (Cell::Letter(ch), _) => write!(f, "{ch}")?,
                (_, Source::Symbol(symbol)) => write!(f, "{}", symbol.to_char().unwrap())?,
                _ => f.write_str("#")?,
            }
        }
        Ok(())
    }
}

/// 把一部分按鍵當成英文之後的組字內容。
#[derive(Debug, Clone, Default)]
pub(super) struct Mixed {
    /// 當成英文的字，一律為半形。
    words: Vec<String>,
    /// 未確認的內容，一個英文字是一個文字符號。
    pub(super) symbols: Vec<Symbol>,
    /// 按空白鍵的位置，以 `symbols` 的索引表示。
    pub(super) breaks: BTreeSet<usize>,
}

impl Mixed {
    /// 去掉前 `n` 個符號。
    fn tail(&self, n: usize) -> Mixed {
        Mixed {
            words: self.words.clone(),
            symbols: self.symbols[n..].to_vec(),
            breaks: self
                .breaks
                .iter()
                .filter_map(|at| at.checked_sub(n))
                .collect(),
        }
    }
    /// 在前面加上不需要判斷的內容。
    fn with_head(self, head: &[Symbol], breaks: impl Iterator<Item = usize>) -> Mixed {
        let shifted = self.breaks.iter().map(|at| at + head.len());
        Mixed {
            breaks: breaks.chain(shifted).collect(),
            symbols: [head, &self.symbols].concat(),
            words: self.words,
        }
    }
}

/// 含英文的候選。
#[derive(Debug, Default)]
pub(super) struct EnglishEntries {
    /// 切出英文的整句。
    sentence: Option<Entry>,
    /// 把同時是中文詞的字也當成英文的整句。
    alternative: Option<Entry>,
    /// 句首的英文字，後面還有其他內容。
    leading: Option<Entry>,
    /// 全部內容當成一個英文字。
    whole: Option<Entry>,
    /// `whole` 是已知的字，排在中文整句之後。
    whole_is_known: bool,
}

impl Lexicon for ChosenWords {
    fn is_word(&self, text: &str) -> bool {
        english::is_word(text)
    }
    fn is_prefix(&self, text: &str) -> bool {
        english::is_prefix(text) || ChosenWords::is_prefix(self, text)
    }
    fn is_chosen(&self, text: &str) -> bool {
        self.contains(text)
    }
}

impl Typed {
    fn slice(&self, range: Range<usize>) -> Typed {
        let inside = |set: &BTreeSet<usize>| {
            let inside = set.range(range.clone());
            inside.map(|at| at - range.start).collect()
        };
        Typed {
            cells: self.cells[range.clone()].to_vec(),
            sources: self.sources[range.clone()].to_vec(),
            starts: inside(&self.starts),
            breaks: inside(&self.breaks),
            after_english: false,
        }
    }
    /// 範圍內的英文字母。
    fn text(&self, range: Range<usize>) -> String {
        let letters = self.cells[range].iter().filter_map(|cell| match cell {
            Cell::Letter(ch) => Some(*ch),
            Cell::Key | Cell::Text => None,
        });
        letters.collect()
    }
}

pub(super) fn is_space(symbol: &Symbol) -> bool {
    matches!(symbol, Symbol::Grapheme(text) if text == " " || text == "　")
}

/// 是否為使用者輸入的一個英文字母。
pub(super) fn is_letter(symbol: &Symbol) -> bool {
    let text = symbol.to_char();
    text.and_then(|text| ascii_letters(&text))
        .is_some_and(|letters| letters.len() == 1)
}

/// 是否為兩個字母以上的英文字。
pub(super) fn is_english_word(text: &str) -> bool {
    ascii_letters(text).is_some_and(|letters| letters.len() > 1)
}

/// 符號中的英文字母，全形視為半形。含有其他文字時回傳 `None`。
fn ascii_letters(text: &str) -> Option<Vec<char>> {
    let letter = |ch: char| {
        let ch = match ch {
            'Ａ'..='Ｚ' | 'ａ'..='ｚ' => char::from_u32(ch as u32 - 0xFEE0)?,
            _ => ch,
        };
        ch.is_ascii_alphabetic().then_some(ch)
    };
    text.chars().map(letter).collect()
}

/// 全為小寫的英文字改成詞表上的寫法，例如 `taiwan` 改為 `Taiwan`，全形維持全形。
///
/// 組字區保留使用者打的字，只在顯示與送出時轉換；含大寫字母的是使用者按 Shift 打的，
/// 維持原樣。不是單一個英文字的文字也維持原樣。
pub(super) fn in_usual_case(text: &str) -> String {
    let letters = match ascii_letters(text) {
        Some(letters) if letters.len() > 1 && !letters.iter().any(char::is_ascii_uppercase) => {
            letters
        }
        _ => return text.to_owned(),
    };
    let word: String = letters.into_iter().collect();
    let Some(usual) = english::canonical(&word) else {
        return text.to_owned();
    };
    let upper = |(ch, usual): (char, u8)| match (usual.is_ascii_uppercase(), ch) {
        (false, _) => ch,
        // 全形小寫與大寫相差 0x20
        (true, 'ａ'..='ｚ') => char::from_u32(ch as u32 - 0x20).unwrap_or(ch),
        (true, _) => ch.to_ascii_uppercase(),
    };
    text.chars().zip(usual.bytes()).map(upper).collect()
}

fn bopomofos(syl: Syllable) -> impl Iterator<Item = Bopomofo> {
    [syl.initial(), syl.medial(), syl.rime(), syl.tone()]
        .into_iter()
        .flatten()
}

impl SharedState {
    pub(super) fn accepts_english_letters(&self) -> bool {
        self.instant_active()
            && self.syl.supports_english()
            && self.options.language_mode == LanguageMode::Chinese
            && !self.options.easy_symbol_input
    }
    /// 處理 Shift＋字母。組字區空白時也留下來，與後面的按鍵一起判斷。
    pub(super) fn press_english_letter(&mut self, ev: KeyboardEvent) -> Option<EditorKeyBehavior> {
        let only_shift = ev.is_state_on(KeyState::Shift)
            && !ev.is_state_on(KeyState::Control)
            && !ev.is_state_on(KeyState::Alt)
            && !ev.is_state_on(KeyState::Super);
        if !only_shift || !ev.ksym.is_atoz() || !self.accepts_english_letters() {
            return None;
        }
        self.settle_syllable();
        let letter = self.letter_symbol(ev.ksym.to_unicode());
        if let Symbol::Grapheme(text) = letter {
            self.insert_grapheme(text);
        }
        Some(EditorKeyBehavior::Absorb)
    }
    /// 記住注音符號是由哪個鍵輸入的。鍵盤排列可能不是 QWERTY，所以只能從按鍵得知。
    pub(super) fn remember_key(&mut self, ev: KeyboardEvent) {
        if ev.has_modifiers() {
            return;
        }
        let mut syl = self.syl.clone();
        syl.clear();
        if syl.key_press(ev) == KeyBehavior::KeyError {
            return;
        }
        let mut symbols = bopomofos(syl.read());
        if let (Some(symbol), None) = (symbols.next(), symbols.next()) {
            self.typed_keys.insert(symbol, ev);
        }
    }
    /// 把 `symbols` 還原成按鍵，`from` 為第一個符號在組字區中的位置。
    ///
    /// 鍵盤不支援英文，或有不是從鍵盤輸入的注音時回傳 `None`。
    pub(super) fn typed(&self, symbols: &[Symbol], from: usize) -> Option<Typed> {
        if !self.syl.supports_english() {
            return None;
        }
        let last = if from > self.instant.from() {
            self.com.symbol_at(from - 1).and_then(|it| it.to_char())
        } else {
            self.instant.confirmed.last().map(|it| it.text.clone())
        };
        let last = last.and_then(|text| text.chars().next_back());
        let mut typed = Typed {
            after_english: last.is_some_and(|ch| ascii_letters(&ch.to_string()).is_some()),
            ..Typed::default()
        };
        for (at, symbol) in (from..).zip(symbols) {
            if self.instant.breaks.contains(&at) {
                typed.breaks.insert(typed.cells.len());
            }
            typed.starts.insert(typed.cells.len());
            match symbol {
                Symbol::Syllable(syl) => {
                    for symbol in bopomofos(*syl) {
                        let ev = *self.typed_keys.get(&symbol)?;
                        typed.cells.push(if ev.ksym.is_atoz() {
                            Cell::Letter(ev.ksym.to_unicode().to_ascii_lowercase())
                        } else {
                            Cell::Key
                        });
                        typed.sources.push(Source::Key(ev));
                    }
                }
                Symbol::Grapheme(text) => match ascii_letters(text) {
                    Some(letters) => {
                        // 兩個字母以上的符號是確認過的英文字，復原時要變回按鍵
                        let was_typed = letters.len() > 1;
                        for ch in letters {
                            typed.cells.push(Cell::Letter(ch));
                            typed.sources.push(match self.key_of_letter(ch) {
                                Some(ev) if was_typed => Source::Key(ev),
                                _ => Source::Symbol(self.letter_symbol(ch)),
                            });
                        }
                    }
                    None => {
                        typed.cells.push(Cell::Text);
                        typed.sources.push(Source::Symbol(symbol.clone()));
                    }
                },
            }
        }
        if self.instant.breaks.contains(&(from + symbols.len())) {
            typed.breaks.insert(typed.cells.len());
        }
        Some(typed)
    }
    /// 輸入這個小寫字母的注音鍵。大寫字母不是由注音鍵輸入的。
    fn key_of_letter(&self, letter: char) -> Option<KeyboardEvent> {
        let mut keys = self.typed_keys.values();
        keys.find(|ev| ev.ksym.to_unicode() == letter).copied()
    }
    fn letter_symbol(&self, letter: char) -> Symbol {
        Symbol::Grapheme(self.in_current_form(&letter.to_string()))
    }
    /// 依目前的全形或半形模式轉換英文。
    fn in_current_form(&self, text: &str) -> String {
        match self.options.character_form {
            CharacterForm::Halfwidth => text.to_owned(),
            CharacterForm::Fullwidth => text.chars().map(full_width_symbol_input).collect(),
        }
    }
    /// 把 `english` 當成英文，其餘的按鍵重新組成音節。
    pub(super) fn mix(&self, typed: &Typed, english: &[Range<usize>]) -> Mixed {
        let mut out = Mixed::default();
        let mut syl = self.syl.clone();
        syl.clear();
        let flush = |syl: &mut dyn super::SyllableEditor, symbols: &mut Vec<Symbol>| {
            let rest = syl.read();
            syl.clear();
            if self.is_known_syllable(rest) {
                symbols.push(Symbol::from(rest));
            } else {
                let chars = rest.to_string();
                symbols.extend(chars.chars().map(|ch| Symbol::Grapheme(ch.to_string())));
            }
        };
        let mut words = english.iter().peekable();
        let mut after_word = typed.after_english;
        let mut at = 0;
        while at < typed.cells.len() {
            let is_break = typed.breaks.contains(&at);
            if is_break || typed.starts.contains(&at) {
                flush(&mut *syl, &mut out.symbols);
            }
            if is_break {
                out.breaks.insert(out.symbols.len());
            }
            if let Some(word) = words.next_if(|word| word.start == at) {
                flush(&mut *syl, &mut out.symbols);
                if after_word && is_break {
                    let space = self.in_current_form(" ");
                    out.symbols.push(Symbol::Grapheme(space));
                }
                let text = typed.text(word.clone());
                out.symbols
                    .push(Symbol::Grapheme(self.in_current_form(&text)));
                out.words.push(text);
                after_word = true;
                at = word.end;
                continue;
            }
            after_word = false;
            match &typed.sources[at] {
                Source::Symbol(symbol) => {
                    flush(&mut *syl, &mut out.symbols);
                    out.symbols.push(symbol.clone());
                }
                Source::Key(ev) => {
                    let known = |syl| self.is_known_syllable(syl);
                    match press_toneless(&mut *syl, *ev, &known) {
                        KeyBehavior::Absorb => {}
                        KeyBehavior::Fuzzy(done) => out.symbols.push(Symbol::from(done)),
                        KeyBehavior::Commit => flush(&mut *syl, &mut out.symbols),
                        _ => {
                            flush(&mut *syl, &mut out.symbols);
                            syl.key_press(*ev);
                        }
                    }
                }
            }
            at += 1;
        }
        flush(&mut *syl, &mut out.symbols);
        if typed.breaks.contains(&typed.cells.len()) {
            out.breaks.insert(out.symbols.len());
        }
        out
    }
    /// 由使用者選取的候選記住或忘記英文字。
    ///
    /// 第一個候選已經包含的英文字不需要記錄。
    pub(super) fn learn_english(&mut self, entry: &Entry) {
        if self.options.disable_auto_learn_phrase || !self.options.auto_learn_user_history {
            return;
        }
        let words = |entry: &Entry| match &entry.mixed {
            Some(mixed) => mixed.words.clone(),
            None => vec![],
        };
        let shown = self.instant.sentence().map(words).unwrap_or_default();
        for word in words(entry) {
            if !shown.contains(&word) {
                self.chosen_words.add(&word);
            }
        }
        let from = self.instant.from();
        let end = entry.pieces.last().map_or(from, |(span, _)| span.end);
        let pending = !self.syl.is_empty() && self.is_known_syllable(self.syl.read());
        if entry.mixed.is_none() && end == self.com.len() + usize::from(pending) {
            for word in shown {
                self.chosen_words.remove(&word);
            }
        }
    }
    /// 確認含英文的候選。涵蓋全部內容時送出，否則留在組字區。
    pub(super) fn confirm_mixed(
        &mut self,
        mixed: &Mixed,
        pieces: Vec<(Range<usize>, String)>,
        text: String,
    ) -> EditorKeyBehavior {
        let from = self.instant.from();
        let end = pieces.last().map_or(from, |(span, _)| span.end);
        let covers_pending = self.syl.is_empty() || self.is_known_syllable(self.syl.read());
        if end == from + mixed.symbols.len() && covers_pending {
            return self.commit_text(self.confirmed_text() + &text);
        }
        self.apply(mixed);
        self.confirm_pieces(pieces, text);
        EditorKeyBehavior::Absorb
    }
    /// 第一個候選含英文時，讓組字區的內容與它一致，才能以詞為單位確認。
    pub(super) fn apply_mixed_sentence(&mut self) {
        let first = self.instant.entries.first();
        if let Some(mixed) = first.and_then(|entry| entry.mixed.clone()) {
            self.apply(&mixed);
        }
    }
    /// 把未確認的英文字變回注音，讓它可以修改，並重新判斷是不是英文。
    pub(super) fn restore_typed_keys(&mut self) {
        let from = self.instant.undecided_from();
        let is_word = |symbol: &Symbol| {
            let text = symbol.to_char();
            text.and_then(|text| ascii_letters(&text))
                .is_some_and(|letters| letters.len() > 1)
        };
        // 確認時加在兩個英文字之間的空格，還原成按過空白鍵的位置
        let mut full = self.with_pending_syllable();
        let before = full.len();
        let mut breaks = BTreeSet::new();
        let mut at = from;
        for (old, symbol) in (from..).zip(full.symbols()[from..].to_vec()) {
            if self.instant.breaks.contains(&old) {
                breaks.insert(at);
                if is_space(&symbol) {
                    full.remove(at);
                    continue;
                }
            }
            at += 1;
        }
        if self.instant.breaks.contains(&self.com.len()) && self.syl.is_empty() {
            breaks.insert(at);
        }
        if full.len() == before && !full.symbols()[from..].iter().any(is_word) {
            return;
        }
        self.instant.breaks.retain(|at| *at < from);
        self.instant.breaks.extend(breaks);
        if let Some(typed) = self.typed(&full.symbols()[from..], from) {
            self.apply_from(from, &self.mix(&typed, &[]));
        }
    }
    /// 以 `mixed` 取代未確認的內容，最後一個音節還沒打完時仍可繼續輸入。
    fn apply(&mut self, mixed: &Mixed) {
        let from = self.instant.from();
        let start = self.instant.undecided_from();
        self.apply_from(start, &mixed.tail(start - from));
    }
    /// 以 `mixed` 取代 `from` 之後的內容。
    fn apply_from(&mut self, from: usize, mixed: &Mixed) {
        self.com.move_cursor_to_end();
        while self.com.len() > from {
            self.com.remove_before_cursor();
        }
        let pending = self.is_known_syllable(self.syl.read());
        if pending {
            self.syl.clear();
        }
        for (at, symbol) in mixed.symbols.iter().enumerate() {
            match symbol {
                Symbol::Syllable(syl) if pending && at + 1 == mixed.symbols.len() => {
                    self.syl.load(*syl);
                }
                Symbol::Syllable(_) => self.com.insert(symbol.clone()),
                Symbol::Grapheme(text) => self.insert_grapheme(text),
            }
        }
        self.instant.breaks.retain(|at| *at < from);
        let breaks = mixed.breaks.iter().map(|at| from + at);
        self.instant.breaks.extend(breaks);
    }
    /// `full` 中從 `from` 開始的內容，有哪些含英文的候選。
    ///
    /// `chinese` 為只有中文的整句。
    pub(super) fn english_entries(
        &mut self,
        full: &Composition,
        from: usize,
        chinese: Option<&Entry>,
    ) -> EnglishEntries {
        let mut found = EnglishEntries::default();
        let start = self.instant.undecided_from();
        if start > full.len() {
            return found;
        }
        let Some(typed) = self.typed(&full.symbols()[start..], start) else {
            return found;
        };
        if !typed.cells.iter().any(|it| matches!(it, Cell::Letter(_))) {
            return found;
        }
        let len = typed.cells.len();
        // 每個符號開始的格，用來把中文詞的位置換算成格
        let starts: Vec<_> = typed.starts.iter().copied().chain([len]).collect();
        let pieces = chinese.map_or(&[][..], |entry| &entry.pieces);
        let chinese: Vec<_> = pieces
            .iter()
            .filter_map(|(span, _)| {
                let cell = |at: usize| starts.get(at.checked_sub(start)?).copied();
                Some(cell(span.start)?..cell(span.end)?)
            })
            .collect();
        let reading = ChineseReading {
            shared: self,
            typed: &typed,
            words: chinese,
        };
        let words = split(
            &typed.cells,
            &typed.breaks,
            typed.after_english,
            &self.chosen_words,
            &reading,
        );
        if let Some(first) = words.english.first() {
            found.sentence = self.english_entry(full, from, &typed, &words.english);
            if start == from && first.start == 0 && first.end < len {
                found.leading = Some(self.leading_entry(from, &typed, first));
            }
        }
        if !words.uncertain.is_empty() {
            let mut all = [words.english, words.uncertain].concat();
            all.sort_by_key(|word| word.start);
            found.alternative = self.english_entry(full, from, &typed, &all);
        }
        if let Some(text) = whole_word(&typed.cells, &typed.breaks) {
            found.whole_is_known =
                english::is_word(&text) || text.starts_with(|ch: char| ch.is_ascii_uppercase());
            found.whole = self.english_entry(full, from, &typed, std::slice::from_ref(&(0..len)));
        }
        found
    }
    /// 只有句首的英文字。已確認的內容也以英文結尾時，包含兩者之間的空格。
    fn leading_entry(&self, from: usize, typed: &Typed, word: &Range<usize>) -> Entry {
        let mixed = self.mix(typed, std::slice::from_ref(word));
        let mut pieces = vec![];
        for (at, symbol) in (from..).zip(&mixed.symbols) {
            let Symbol::Grapheme(text) = symbol else {
                break;
            };
            pieces.push((at..at + 1, in_usual_case(text)));
            if ascii_letters(text).is_some() {
                break;
            }
        }
        Entry {
            text: pieces.iter().map(|(_, text)| &**text).collect(),
            pieces,
            mixed: Some(mixed),
            raw_zhuyin: false,
        }
    }
    /// 把 `words` 當成英文的整句。
    fn english_entry(
        &mut self,
        full: &Composition,
        from: usize,
        typed: &Typed,
        words: &[Range<usize>],
    ) -> Option<Entry> {
        let start = self.instant.undecided_from();
        let mixed = self.mix(typed, words);
        let mut com = full.clone();
        while com.len() > start {
            com.remove(com.len() - 1);
        }
        for symbol in &mixed.symbols {
            if let Symbol::Grapheme(text) = symbol {
                // 不在字串表中的符號無法轉換
                self.string_table.intern(text);
            }
            com.push(symbol.clone());
        }
        let breaks = self.instant.breaks.range(from..start).map(|at| at - from);
        let mixed = mixed.with_head(&full.symbols()[from..start], breaks);
        let pieces = self.convert_from(&com, from);
        (!pieces.is_empty()).then(|| Entry {
            text: pieces.iter().map(|(_, text)| &**text).collect(),
            pieces,
            mixed: Some(mixed),
            raw_zhuyin: false,
        })
    }
}

impl EnglishEntries {
    /// 加入中文的候選，文字相同的只留下較前面的。
    pub(super) fn merge_into(self, entries: &mut Vec<Entry>, per_page: usize) {
        // 第 0 筆獨佔一列，所以第一頁最後一個的索引就是每頁的個數
        let last_on_page = per_page.max(1);
        let whole_at = if self.whole_is_known && self.sentence.is_none() {
            1
        } else {
            last_on_page
        };
        let others = [self.alternative, self.leading].into_iter().flatten();
        for (at, entry) in (1..).zip(others) {
            entries.insert(entries.len().min(at), entry);
        }
        if let Some(entry) = self.sentence {
            entries.insert(0, entry);
        }
        // 先移除重複的，最後一個的位置才正確
        let mut seen = std::collections::HashSet::new();
        entries.retain(|entry| seen.insert(entry.text.clone()));
        if let Some(entry) = self.whole
            && seen.insert(entry.text.clone())
        {
            entries.insert(entries.len().min(whole_at), entry);
        }
    }
}
