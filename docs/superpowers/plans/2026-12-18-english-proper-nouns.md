# 英文專有名詞與自動大小寫 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 讓 taiwan、japan 等專有名詞在中英混打時被認成英文，且全小寫輸入時輸出詞表上的正確寫法（Taiwan、iPhone）。

**Architecture:** `english_extra.txt` 改記正確寫法並依小寫排序；`english.rs` 的二分搜尋改為不分大小寫，並新增 `canonical()`；`instant_english.rs` 的 `mix()` 在放入英文字時套用正確寫法。判斷英文的 `english_split.rs` 不動。

**Tech Stack:** Rust（libchewing），`cargo test`，`examples/instant_eval`。

**Spec:** `docs/superpowers/specs/2026-12-18-english-proper-nouns-design.md`

## Global Constraints

- 程式碼註解用繁體中文，縮排 2 個空白以外的部分依 `rustfmt.toml`（Rust 檔案照既有格式，以 `cargo fmt` 為準）。
- `english.txt` 不修改。
- `english_extra.txt`：每行一個字，只含 ASCII 字母，長度 ≥ 2，依 ASCII 小寫排序且不重複；含大寫的字，其小寫不在 `english.txt`。
- 只有輸入全為小寫時才改寫法；輸入含任何大寫照原樣。
- `ChosenWords` 仍存小寫。

## Review Focus

- 全形模式下輸入 taiwan：應輸出全形的 Ｔａｉｗａｎ（`in_current_form` 在換寫法之後套用）。→ Task 2 測試 `canonical_spelling_in_fullwidth`。
- 選取第二候選的 taiwan 後，`ChosenWords` 記成小寫、下次仍顯示 Taiwan。→ Task 2 測試 `chosen_word_keeps_canonical_spelling`。
- 一般字 may、march 在句子中不變大寫。→ Task 3 測試 `common_words_stay_lowercase`。
- 打中文時誤判英文的比例不能上升（短地名如 Iran、Rome、Oslo）。→ Task 3 Step 5 eval 比較。
- `is_prefix("tai")` 在混合大小寫的行上仍正確。→ Task 1 測試。

---

### Task 1: 不分大小寫的詞表查詢與 `canonical()`

**Files:**
- Modify: `src/editor/english.rs`
- Modify: `src/editor/data/english_extra.txt`（品牌與縮寫改寫法，見設計文件清單）

**Interfaces:**
- Produces: `pub(crate) fn canonical(text: &str) -> Option<&'static str>` — 詞表中與 `text` 不分大小寫相同的字的寫法；沒有時為 `None`。`is_word`、`is_prefix` 簽名不變。

- [ ] **Step 1: 寫失敗的測試**（`english.rs` 的 `tests`）
  - `canonical_spelling`：`canonical("iphone") == Some("iPhone")`、`canonical("IPHONE") == Some("iPhone")`、`canonical("api") == Some("API")`、`canonical("git") == Some("git")`、`canonical("meeting") == Some("meeting")`、`canonical("xqz") == None`；`is_word("iPhone")`、`is_prefix("ipho")`、`is_prefix("IPHO")` 皆為真。
  - `lists_are_sorted_lowercase_lines` 改為：`WORDS` 維持原檢查；`EXTRA` 依 `to_ascii_lowercase()` 嚴格遞增、全為 ASCII 字母、長度 ≥ 2；`EXTRA` 中含大寫的字，`first_from(WORDS, lower) != lower`。
- [ ] **Step 2:** `cargo test --lib editor::english::` → `canonical` 未定義而編譯失敗。
- [ ] **Step 3:** `first_from` 比較改用 `word.bytes().map(|b| b.to_ascii_lowercase()).cmp(text.bytes())`（`text` 已是小寫）；`is_word`/`is_prefix` 比較時對 `first_from` 的結果做 `eq_ignore_ascii_case` 與小寫的 `starts_with`。實作 `canonical`。修改 `english_extra.txt` 的寫法並依小寫重新排序。
- [ ] **Step 4:** `cargo test --lib` → 全部通過（`known_word_is_first` 等若因 google → Google 失敗，改其斷言為 `Google`）。
- [ ] **Step 5:** Commit `feat: keep the spelling of brands and acronyms in the English list`

### Task 2: 全小寫輸入時輸出正確寫法

**Files:**
- Modify: `src/editor/instant_english.rs`（`mix()`，約 302–311 行）
- Test: `src/editor/english_tests.rs`

**Interfaces:**
- Consumes: `english::canonical(text: &str) -> Option<&'static str>`（Task 1）

- [ ] **Step 1: 寫失敗的測試**
  - `canonical_spelling_when_typed_in_lowercase`：`type_keys("iphone")` → `items[0] == "iPhone"`；按 Enter 送出的文字為 `iPhone`。
  - `typed_capitals_are_kept`：`type_keys("IPhone")`（大寫代表 Shift）→ `items[0] == "IPhone"`。
  - `canonical_spelling_in_fullwidth`：全形模式下 `iphone` → `items[0] == "ｉＰｈｏｎｅ"`。
  - `chosen_word_keeps_canonical_spelling`：選取含 `iPhone` 的候選後 `ChosenWords::contains("iphone")`，再輸入 `iphone` 仍顯示 `iPhone`。
- [ ] **Step 2:** `cargo test --lib editor::english_tests` → 新測試失敗（顯示 `iphone`）。
- [ ] **Step 3:** 在 `instant_english.rs` 新增 `pub(super) fn in_usual_case(text: &str) -> String`（單一個全小寫英文字換成詞表寫法，全形維持全形）。組字區不改，只在 `convert_from()`、`leading_entry()` 與 `instant_view()` 的組字區文字套用。
  （最初在 `mix()` 改寫組字區，但按 Shift 打的 `Google` 確認後退格會失去大寫並變成中文，因此改為只在輸出時轉換。測試 `shift_typed_word_keeps_its_capital_after_backspace` 防止回歸。）
- [ ] **Step 4:** `cargo test --lib` → 全部通過。
- [ ] **Step 5:** Commit `feat: write English words with their usual capitals`

### Task 3: 補專有名詞

**Files:**
- Modify: `src/editor/data/english_extra.txt`
- Test: `src/editor/english_tests.rs`

- [ ] **Step 1: 寫失敗的測試**
  - `proper_nouns_are_english`：`taiwan`、`japan`、`america`、`monday`、`january`、`taipei`、`tokyo`、`english` 各自輸入 → `items[0]` 分別為 `Taiwan`、`Japan`、`America`、`Monday`、`January`、`Taipei`、`Tokyo`、`English`。
  - `proper_noun_in_sentence`：`i love taiwan` → `items[0] == "i love Taiwan"`。
  - `common_words_stay_lowercase`：`english::canonical` 對 `march`、`may`、`august`、`china`、`turkey`、`polish`、`french` 回傳全小寫。
- [ ] **Step 2:** `cargo test --lib editor::english_tests` → 失敗。
- [ ] **Step 3:** 依設計文件清單把專有名詞加入 `english_extra.txt`，依小寫排序；遇到其小寫已在 `english.txt` 的字（Task 1 的測試會擋）就刪掉。
- [ ] **Step 4:** `cargo test --lib` → 全部通過。
- [ ] **Step 5:** `cargo build --release --example instant_eval`，執行 `instant_eval tests/data examples/instant_eval.tsv --mixed` 與 `... examples/instant_eval_english.txt --english`，和修改前的結果比較。中文誤判為英文的比例上升時，找出誤判例中的新字並移除，重跑直到不高於修改前。
- [ ] **Step 6:** Commit `feat: add common proper nouns to the English list`
