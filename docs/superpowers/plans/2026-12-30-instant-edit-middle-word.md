# 即時候選模式修改句子中間的詞 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 即時候選模式中，用 Ctrl+← → 移到句子中間的字，選詞替換後回到整句。

**Architecture:** 修改狀態 `EditState` 放在 `InstantState.edit`，有自己的候選與反白；原本的 `entries` 不動，
所以 `sentence()` 與 `instant_final_text()` 仍取得沒有標記的整句。替換以現有的 `fix_text`（`SelectionKind::Manual`）固定。
Windows 前端只需要把 Ctrl+← → 留給編輯器。

**Tech Stack:** Rust；`libchewing`、`windows-chewing-tsf`（以本機路徑相依 `../libchewing/`）

**Spec:** `docs/superpowers/specs/2026-12-30-instant-edit-middle-word-design.md`

## Global Constraints

- 沒按 Ctrl+← → 時，候選、排序與按鍵行為不可有任何改變；現有測試不修改就全部通過。
- 目前的字以半形的 `[]` 標示在第 0 筆（整句）上。不修改 `InstantView` 的欄位、C API 與候選視窗。
- 不寫入自訂詞、使用者歷史或英文字紀錄。
- 註解用繁體中文，用詞採台灣用語；沿用 repo 現有的 rustfmt 格式。
- 不可編譯 Debug 版，不可執行 `cargo clean`。編譯與測試在 PowerShell 執行，並在同一次指令最前面加上：
  `$p = Get-Process -Id $PID; $p.ProcessorAffinity = [IntPtr]((1L -shl ([Environment]::ProcessorCount - 1)) - 1); $p.PriorityClass = 'BelowNormal'`
  （12 核心，所以平行數為 11。以下指令省略這段。）
- `libchewing` 在目前的 `rookie-main` 上 commit；`windows-chewing-tsf` 在 `main`，先開 `feat/instant-edit` 分支。不 push。

## Review Focus

1. 只按下或放開 Shift、Ctrl（編輯器可能收到修飾鍵本身）：不可結束修改。→ Task 1
2. 前端每次按鍵前都呼叫 `set_editor_options`：內容沒變時不可結束修改。→ Task 1
3. 選的詞從原本的詞中間開始：前後剩下的字維持原樣，送出的文字等於畫面。→ Task 2
4. 換詞後繼續打字，新的注音可能讓前面的注音被重新判斷成英文：換好的詞不可消失。→ Task 3
5. 組字區只有標點、英文或已確認的詞時按 Ctrl+← →：沒有作用，不當機，也不移動反白。→ Task 1

## 檔案

- Create: `src/editor/instant_edit.rs`：修改狀態、按鍵、候選與替換。
- Create: `src/editor/instant_edit_tests.rs`：整合測試。
- Modify: `src/editor/instant.rs`、`src/editor/instant_english.rs`、`src/editor/mod.rs`（宣告模組）、`NEWS`。
- Modify（windows-chewing-tsf）: `tip/src/text_service/preedit.rs`、`tip/src/text_service/chewing.rs`、`CHANGELOG.md`。

---

### Task 1: 移動位置並列出從該字開始的詞

**Files:**
- Create: `src/editor/instant_edit.rs`、`src/editor/instant_edit_tests.rs`
- Modify: `src/editor/instant.rs`（`next`、`InstantState`、`move_highlight`、`instant_view`、`refresh_instant`、`compute_entries`）、`src/editor/mod.rs:56-59`

**Interfaces:**
- Produces（皆為 `pub(super)`）:
  - `struct EditState { at: usize, entries: Vec<Entry>, highlight: usize }`；`InstantState.edit: Option<EditState>`，預設 `None`。
    `at` 是「顯示中的整句」的位置：整句含英文時以 `mixed.symbols` 為準，否則以 `with_pending_syllable()` 為準。
  - `SharedState::press_edit_key(&mut self, ev: KeyboardEvent) -> Option<EditorKeyBehavior>`：`None` 代表交給 `next` 繼續處理。
  - `SharedState::shown_symbols(&self) -> Vec<Symbol>`：顯示中整句的全部符號，索引與 `at` 一致。
  - `SharedState::words_from(&self, syllables: &[Syllable], previous: Vec<CompositeEntry>) -> Vec<(usize, String)>`（在 `instant.rs`）：
    從 `compute_entries` 的迴圈抽出，回傳（音節數, 文字），由長到短，不去除重複。`compute_entries` 改用它，結果不變。

**測試資料與輔助函式**（寫在 `instant_edit_tests.rs`，後面的 Task 共用）：

```rust
const CITY: &[(&str, &str)] = &[
    ("哪個", "ㄋㄚˇ ㄍㄜˋ"), ("程式", "ㄔㄥˊ ㄕˋ"), ("造成", "ㄗㄠˋ ㄔㄥˊ"),
    ("哪", "ㄋㄚˇ"), ("個", "ㄍㄜˋ"), ("城", "ㄔㄥˊ"), ("成", "ㄔㄥˊ"),
    ("市", "ㄕˋ"), ("是", "ㄕˋ"), ("造", "ㄗㄠˋ"),
];
/// 打完「哪個城市造成」的編輯器。「城市」是自訂詞，所以排在「程式」前面。
fn city() -> Editor {
    let mut ed = instant_editor(CITY, &[("城市", "ㄔㄥˊ ㄕˋ")]);
    type_keys(&mut ed, "s83ek4t/6g4yl4t/6");
    assert_eq!("哪個城市造成", view(&ed).items[0]);
    ed
}
/// 按 `n` 次 Ctrl＋`ksym`。
fn ctrl(ed: &mut Editor, ksym: Keysym, n: usize) -> EditorKeyBehavior
```

- [ ] **Step 1: 寫失敗的測試**

  - `ctrl_left_moves_one_character`：`city()` 後 Ctrl+← 依序按 1～6 次，`items[0]` 為
    `哪個城市造[成]`、`哪個城市[造]成`、`哪個城[市]造成`、`哪個[城]市造成`、`哪[個]城市造成`、`[哪]個城市造成`；
    第 7 次仍為最後一個。每次 `has_sentence` 為真，`highlighted` 為 1，`preedit` 與修改前相同，回傳 `Absorb`。
  - `lists_words_starting_at_the_character`：按 4 次後，`items` 含 `程式`、`城市`、`城`、`成`，
    不含 `哪個`、`造成` 與注音原文，兩個字的排在一個字的前面。
  - `ctrl_right_moves_back_and_leaves`：按 2 次 ←、1 次 → 得 `哪個城市造[成]`；再按 → 後 `view` 等於修改前的 `view`。
    不在修改中時按 →，`view` 不變。
  - `escape_and_backspace_only_cancel`：各在按 4 次 ← 後按下，`view` 等於修改前的 `view`。`SYM_TAB`、`SYM_DELETE` 也相同。
  - `typing_leaves_editing_first`：按 4 次 ← 後輸入 `s8`，`items[0]` 不含 `[`，`preedit` 結尾為 `ㄔㄥˊ ㄋㄚ`。
  - `modifier_keys_keep_editing`：修改中按 `SYM_LEFTSHIFT`、`SYM_RIGHTSHIFT`、`SYM_LEFTCTRL`、`SYM_RIGHTCTRL`、`SYM_LEFTALT`、`SYM_RIGHTALT`，`view` 不變。
  - `unchanged_options_keep_editing`：修改中呼叫 `ed.set_editor_options(|_| {})`，`view` 不變。
  - `final_text_has_no_mark`：修改中 `instant_final_text()` 為 `Some("哪個城市造成")`；`commit()` 後 `display_commit()` 相同。
  - `skips_punctuation`：在「哪個，城市」（中間以 `ed.shared.insert_grapheme("，")` 加入）按 3 次 ←，得 `哪[個]，城市`。
  - `nothing_to_edit`：空白時 Ctrl+← 回傳 `Ignore`；只有標點、只有已確認的詞時回傳 `Absorb`，`view` 不變。
  - `confirmed_words_are_not_edited`：先確認 `哪個`，按 10 次 ←，停在 `[城]市造成`。
  - `pending_syllable_can_be_edited`：輸入 `s83ek4t/`，按 1 次 ←，標記在最後一個字，候選含 `城`，未完成的音節仍在（`entering_syllable()`）。

- [ ] **Step 2: 執行並確認失敗**

  Run: `cargo test --release --lib -j 11 instant_edit -- --test-threads=11`
  Expected: 編譯通過，`ctrl_left_moves_one_character` 等測試失敗（目前 Ctrl+← 只移動反白）。

- [ ] **Step 3: 抽出 `words_from`，並加入 `EditState` 與 `shown_symbols`**

- [ ] **Step 4: 實作 `press_edit_key`，在 `instant::next` 的 `is_empty` 判斷之後、`remember_key` 與 `press_english_letter` 之前呼叫**

  - Ctrl（沒有 Shift、Alt）加 ← →：移到前／後一個「是音節」的位置，範圍從 `instant.from()` 起。開始修改時把 `instant.highlight` 歸零。
    找不到可改的字時回傳 `Absorb`。空白的情況由 `next` 原本的判斷交給 `Entering`。
  - 不在修改中：其他按鍵回傳 `None`。
  - 修改中：修飾鍵本身回傳 `Absorb`；← → ↑ ↓、Page Up／Down、Home、End 移動 `edit` 的反白；
    Esc、倒退鍵、Tab、Delete 結束修改並回傳 `Absorb`；Enter 在這個 Task 先只結束修改；其他按鍵結束修改後回傳 `None`。

- [ ] **Step 5: 計算修改中的候選**

  - 第 0 筆：顯示中的整句，在 `at` 的字外加 `[]`。包含 `at` 的詞若字數與音節數不同（縮寫展開），標記整個詞。
  - 其餘：`words_from` 查從 `at` 起連續的音節（最多 `SyllableVec::MAX_LEN` 個），去除重複文字。
    前文為緊接在 `at` 之前的詞；`at` 在詞中間時用前一個字；前面是標點時沒有前文；`at` 等於 `from` 時用 `last_confirmed_word()`。
  - 反白為 1；沒有任何詞時為 0。
  - `move_highlight` 與 `instant_view` 在修改中改用 `edit` 的候選與反白。
  - `refresh_instant` 只有在內容改變而重新計算時才清除 `edit`。

- [ ] **Step 6: 執行全部測試**

  Run: `cargo test --release -j 11 -- --test-threads=11`
  Expected: 全部通過，現有測試沒有修改。

- [ ] **Step 7: Commit** `feat(editor): list words from any character in the sentence`

---

### Task 2: 以選定的詞替換

**Files:**
- Modify: `src/editor/instant_edit.rs`、`src/editor/instant_edit_tests.rs`、`NEWS`

**Interfaces:**
- Consumes: Task 1 的 `EditState`、`press_edit_key`、`shown_symbols`；現有的 `fix_text`、`settle_syllable`、`apply_mixed_sentence`。
- Produces: `SharedState::replace_word(&mut self) -> EditorKeyBehavior`（`pub(super)`），由修改中的 Enter 呼叫，一律回傳 `Absorb`。

- [ ] **Step 1: 寫失敗的測試**

  - `replaces_city_with_program`：`city()`，4 次 Ctrl+←，`move_to("程式")`，Enter 回傳 `Absorb`；
    `items[0]` 為 `哪個程式造成`，`highlighted` 為 0，`confirmed_len` 為 0，`preedit` 不變。再按 Enter 回傳 `Commit`，`display_commit()` 為 `哪個程式造成`。
  - `enter_on_the_sentence_changes_nothing`：修改中按 Home 再按 Enter，`view` 等於修改前的 `view`。
  - `replaced_word_stays_while_typing`：換成 `程式` 後輸入 `g4`，`items[0]` 以 `哪個程式` 開頭且共 7 個字。
  - `replacing_from_inside_a_word_keeps_the_rest`：在 `[市]`（3 次 ←）選 `是`，得 `哪個城是造成`。
  - `replaces_two_places`：先換 `程式`，再把 `個` 之前的 `哪個` 保持不動，於 `[造]`（2 次 ←）選 `造`，得 `哪個程式造成`；
    接著把 `[程]`（4 次 ←）換成 `城市`，得 `哪個城市造成`。
  - `other_words_do_not_change`：以自訂詞讓「城市造」這類較長的詞存在（`("成事造", "ㄔㄥˊ ㄕˋ ㄗㄠˋ")`），
    換成 `程式` 後，前面的 `哪個` 與選定的 `程式` 的文字不變。
  - `replacing_pending_syllable_finishes_it`：輸入 `s83ek4t/`，按 1 次 ←，選 `成`，得 `哪個成`，`entering_syllable()` 為假。
  - `unused_pending_syllable_can_continue`：輸入 `s83ek4t/6g4yl4t/`，把 `城市` 換成 `程式` 後仍 `entering_syllable()`，再按 `6` 後以 `哪個程式` 開頭。
  - `backspace_after_replacing`：換好後按倒退鍵只影響最後一個音節，`items[0]` 仍以 `哪個程式` 開頭。
  - `replacing_does_not_learn`：替換並送出後，以相同按鍵重打，`items[0]` 仍為 `哪個城市造成`。

- [ ] **Step 2: 執行並確認失敗**

  Run: `cargo test --release --lib -j 11 instant_edit -- --test-threads=11`
  Expected: 上列測試失敗（Enter 只結束修改）。

- [ ] **Step 3: 實作 `replace_word`**

  1. 取出 `edit` 與替換前的整句 `pieces`。反白為 0 時到此結束。
  2. 呼叫 `apply_mixed_sentence()`，讓組字區的位置與 `pieces` 一致。
  3. 選定的範圍超過 `com.len()` 時呼叫 `settle_syllable()`。
  4. 固定其他詞：沒有重疊的詞整個固定，但最後一個詞不固定；與選定範圍重疊的詞，範圍外的字逐字固定。
     以下情況略過：全是標點或英文的詞、字數與音節數不同而需要逐字固定的詞、超過 `com.len()` 的部分（還沒打完的音節）。
  5. 最後以 `fix_text` 固定選定的詞。候選由 `settle_instant` 重新計算。

- [ ] **Step 4: 執行全部測試**

  Run: `cargo test --release -j 11 -- --test-threads=11`
  Expected: 全部通過。

- [ ] **Step 5: 在 `NEWS` 的 `instant_candidates` 項目補上**

  `Ctrl+Left and Ctrl+Right move through the sentence to replace a word in the middle.`

- [ ] **Step 6: Commit** `feat(editor): replace a word in the middle of the sentence`

---

### Task 3: 含英文的句子

> 實作時改用 `InstantState.locked`（換詞後不再重新判斷中英文的長度）取代下述的 `edited` 與保留共同開頭，
> 因為句中已有的英文字也會被重新切分。測試與預期結果不變。

目前 `english_entry` 與 `apply` 會先移除全部未確認的符號再重建，選字會跟著消失，後面打的字也可能讓固定的詞被當成英文。

**Files:**
- Modify: `src/editor/instant.rs`（`InstantState`）、`src/editor/instant_english.rs`（`english_entries`、`english_entry`、`apply`）、`src/editor/instant_edit.rs`
- Test: `src/editor/instant_edit_tests.rs`

**Interfaces:**
- Consumes: Task 2 的 `replace_word`。
- Produces: `InstantState.edited: bool`，第一次替換時設為真，`clear_instant` 時隨預設值清除。
  為假時，`instant_english.rs` 的行為必須與現在完全相同（包含 Ctrl＋數字加詞後的行為）。

- [ ] **Step 1: 寫失敗的測試**（使用 `english_editor` 與 `SENTENCE`，另加同音詞 `("金天", "ㄐㄧㄣ ㄊㄧㄢ")`，`今天` 放在自訂詞）

  - `edits_chinese_beside_english`：依 `english_inside_a_sentence` 的輸入方式打出含 `今天` 與英文字的句子，移到 `[今]`，選 `金天`；
    整句只有 `今天` 變成 `金天`，英文字與其他詞不變，Enter 送出的文字等於 `items[0]`。
  - `skips_english_words`：連續按 Ctrl+← 時，標記不曾落在英文字上。
  - `typing_english_after_replacing_keeps_the_word`：只打 `今天` 並換成 `金天`，再打空白鍵與 `google`；`items[0]` 以 `金天` 開頭並含 `Google`。
  - `replaced_word_never_becomes_english`：用 `[("日子", "ㄖˋ ㄗ˙")]`，輸入 `by`，移到 `[日]` 選 `日子`，再輸入 `e`；`items[0]` 以 `日子` 開頭。

- [ ] **Step 2: 執行並確認失敗**

  Run: `cargo test --release --lib -j 11 instant_edit -- --test-threads=11`
  Expected: 至少 `typing_english_after_replacing_keeps_the_word` 與 `replaced_word_never_becomes_english` 失敗。

- [ ] **Step 3: `edited` 為真時保留選字**

  - `english_entry`、`apply`：從 `from` 起與 `mixed.symbols` 相同的開頭部分不移除，只重建後面不同的部分。
    `apply` 中，未完成的音節仍依現有規則放回 `syl`。
  - `english_entries`：與 `Manual` 選字重疊的英文範圍不採用（`english` 與 `uncertain` 都要過濾）；未確認的範圍內有 `Manual` 選字時不產生 `whole`。

- [ ] **Step 4: 執行全部測試與檢查**

  Run: `cargo test --release -j 11 -- --test-threads=11`，再執行 `cargo clippy --release -j 11 --all-targets` 與 `cargo fmt --check`
  Expected: 測試全部通過，沒有新增的警告，格式無差異。

- [ ] **Step 5: 加入亂數測試 `random_edits_keep_text_consistent`**

  用 `Lcg(1)` 跑 2,000 回合，從注音鍵、`google` 的字母、空白鍵、Ctrl+← →、方向鍵、Enter、倒退鍵中隨機按 30 鍵。
  不可當機；每次 Enter 回傳 `Commit` 時，送出的文字等於按鍵前「已確認的文字＋反白的候選」；修改中的 Enter 不可回傳 `Commit`。

- [ ] **Step 6: Commit** `feat(editor): keep replaced words in sentences with English`

---

### Task 4: Windows 前端留下 Ctrl+← →

**Files:**（在 `E:\Works\chewing\windows-chewing-tsf`）
- Modify: `tip/src/text_service/preedit.rs`、`tip/src/text_service/chewing.rs`（`test_keydown` 的 Ctrl 判斷）、`CHANGELOG.md`

**Interfaces:**
- Consumes: `Editor::instant_view()`、`Editor::is_selecting()`。
- Produces: `pub(super) fn is_edit_key(editor: &Editor, evt: &KeyboardEvent) -> bool`（在 `preedit.rs`）。

- [ ] **Step 1: 開分支** `git switch -c feat/instant-edit`

- [ ] **Step 2: 寫失敗的測試**（在 `preedit.rs` 的 `tests`）

  - `ctrl_arrows_go_to_editor_while_composing`：`editor(true)` 輸入 `5eb` 後，Ctrl+← 與 Ctrl+→ 為真；
    Ctrl+↑、Ctrl+C、不按 Ctrl 的 ←、Ctrl+Shift+←、Ctrl+Alt+← 為假。
  - 沒有輸入時為假；`editor(false)` 輸入 `5eb` 後為假；按 `` ` `` 開啟符號選單時為假。

- [ ] **Step 3: 執行並確認失敗**

  Run: `cargo test --release -p chewing_tip -j 11 -- --test-threads=11`
  Expected: 找不到 `is_edit_key`，編譯失敗。

- [ ] **Step 4: 實作 `is_edit_key`，並在 `test_keydown` 的 `if evt.is_state_on(KeyState::Control)` 內最前面使用，為真時回傳 `Ok(true)`**

- [ ] **Step 5: 執行測試**

  Run: 同 Step 3
  Expected: 全部通過。

- [ ] **Step 6: 在 `CHANGELOG.md` 的 Unreleased／Features 加入**

  ```
  - tip: press Ctrl+Left or Ctrl+Right in the "instant candidates" mode to move
    through the sentence and replace a word in the middle.
  ```

- [ ] **Step 7: Commit** `feat(tip): edit the middle of the sentence with Ctrl and arrows`

- [ ] **Step 8: 請使用者手動驗證**

  安裝會取代使用中的輸入法，由使用者決定何時進行。在記事本與 Chrome 輸入「不知道是哪個城市造成」，按 4 次 Ctrl+← 換成「程式」；
  確認沒有組字時 Ctrl+← 仍是應用程式的逐詞移動。
