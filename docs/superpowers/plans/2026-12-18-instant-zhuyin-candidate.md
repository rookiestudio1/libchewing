# 即時候選模式的注音原文候選 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 即時候選清單最後多一項「注音原文」，選它就把打的注音原樣送出；End 鍵跳到這一項。

**Architecture:** `Entry` 新增 `raw_zhuyin` 標記。`refresh_instant` 在中英文候選合併之後附加這一項。`confirm_instant` 遇到它時直接送出，不經過英文學習。原本把第一個候選當成「整句」的地方改用新的 `sentence()`，讓注音原文不會被當成整句。`step` 新增 `Move::End`。

**Tech Stack:** Rust（libchewing），`cargo test --lib`。

**Spec:** `docs/superpowers/specs/2026-12-18-instant-zhuyin-candidate-design.md`

## Global Constraints

- 程式碼註解用繁體中文；Rust 檔案照既有格式（`rustfmt.toml`，4 個空白縮排）。不要對整個 crate 執行 `cargo fmt`，它會改到不相關的檔案。
- 注音原文的音節之間不加空格。
- 選注音原文不可寫入自訂詞、使用者歷史或英文字紀錄（`chosen_words`）。
- 其他候選的內容與順序不變；注音原文永遠是最後一項。

## Review Focus

- 未完成的注音查無此音、而且沒有其他候選時，注音原文是唯一的一項，也就是第 0 筆。這時 Enter 會直接送出注音；原本這種情況會發出提示音。→ Task 1 更新 `invalid_tail_is_kept`。
- 查無此音的注音改了聲調（ㄅㄥˊ → ㄅㄥˇ）時，組字區的音節沒變，候選卻必須跟著更新。→ Task 1 測試 `raw_zhuyin_follows_invalid_pending`。
- 注音原文是第 0 筆時，`instant_final_text` 不可把查無此音的注音加兩次。→ Task 1 測試 `final_text_does_not_repeat_raw_zhuyin`。
- 第一個候選含英文時，選注音原文不可讓 `chosen_words` 忘記英文字。→ Task 1 測試 `raw_zhuyin_keeps_chosen_english`。
- 標點夾在音節中間時要照原樣保留。→ Task 1 測試 `raw_zhuyin_keeps_punctuation`。

---

### Task 1: 注音原文候選

**Files:**
- Modify: `src/editor/instant.rs`（`Entry`、`Content`、`InstantState`、`refresh_instant`、`confirm_instant`、`instant_final_text`、`last_characters`、`compute_entries`）
- Modify: `src/editor/instant_english.rs`（兩處 `Entry { .. }` 加上 `raw_zhuyin: false`；`learn_english` 第 386 行改用 `sentence()`）
- Test: `src/editor/instant_tests.rs`

**Interfaces:**
- Produces:
  - `Entry` 新欄位 `pub(crate) raw_zhuyin: bool`。所有既有的建構處填 `false`。
  - `InstantState::sentence(&self) -> Option<&Entry>`：第一個候選，但不包含注音原文。
  - `SharedState::raw_zhuyin_entry(&self, from: usize) -> Option<Entry>`：`text` 由 `self.com.symbols()[from..]` 組成，音節用 `syl.to_string()`，文字用 `in_usual_case`，最後接上 `self.syl.read()`（只要不是空的就接，不論是否成立）。沒有任何音節而且注音緩衝區是空的時回傳 `None`。`pieces` 為 `vec![(from..self.com.len(), text.clone())]`，`mixed: None`。

- [ ] **Step 1: 寫失敗的測試**

在 `instant_tests.rs` 加入以下測試，並新增輔助函式 `fn items(ed: &Editor) -> Vec<String>`，回傳全部候選的文字（`ed.shared.instant.entries` 的 `text`）。

```rust
#[test]
fn raw_zhuyin_is_last_candidate() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    assert_eq!("ㄓㄍ", items(&ed).last().unwrap());
    assert_ne!("ㄓㄍ", items(&ed)[0]);
}

#[test]
fn raw_zhuyin_keeps_tone_and_invalid_pending() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    type_keys(&mut ed, "5e1/6");
    assert_eq!("ㄓㄍㄅㄥˊ", items(&ed).last().unwrap());
}

#[test]
fn raw_zhuyin_keeps_punctuation() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e<b");
    assert_eq!("ㄓㄍ，ㄖ", items(&ed).last().unwrap());
}

#[test]
fn raw_zhuyin_follows_invalid_pending() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    type_keys(&mut ed, "5e1/6");
    // 直接換聲調，中間不經過成立的 ㄅㄥ，組字區的音節完全沒變
    type_keys(&mut ed, "3");
    assert_eq!("ㄅㄥˇ", ed.shared.syl.read().to_string());
    assert_eq!("ㄓㄍㄅㄥˇ", items(&ed).last().unwrap());
}

#[test]
fn choosing_raw_zhuyin_commits_it() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    let last = ed.shared.instant.entries.len() - 1;
    ed.shared.instant.highlight = last;
    assert_eq!(EditorKeyBehavior::Commit, press(&mut ed, SYM_RETURN));
    assert_eq!("ㄓㄍ", ed.display_commit());
}

#[test]
fn raw_zhuyin_after_confirmed_word() {
    let mut ed = instant_editor(CHINA, &[]);
    confirm_china(&mut ed);
    let last = ed.shared.instant.entries.len() - 1;
    ed.shared.instant.highlight = last;
    press(&mut ed, SYM_RETURN);
    assert_eq!("中國ㄖ", ed.display_commit());
}

#[test]
fn final_text_does_not_repeat_raw_zhuyin() {
    let mut ed = instant_editor(&china_and_collapse(), &[]);
    type_keys(&mut ed, "1/6");
    assert_eq!(vec!["ㄅㄥˊ"], items(&ed));
    assert_eq!(Some("ㄅㄥˊ".to_owned()), ed.shared.instant_final_text());
}
```

`english_tests.rs` 加入（沿用該檔的 `first`、`commit` 輔助函式）：

```rust
#[test]
fn raw_zhuyin_keeps_chosen_english() {
    let mut ed = english_editor(&[("出席", "ㄔㄨ ㄒㄧˊ")], &[]);
    commit(&mut ed, "tv", "TV");
    type_keys(&mut ed, "tv");
    let last = ed.shared.instant.entries.len() - 1;
    ed.shared.instant.highlight = last;
    press(&mut ed, SYM_RETURN);
    assert!(ed.shared.chosen_words.contains("tv"));
}
```

把 `invalid_tail_is_kept` 的最後兩行改成：第二次 Enter 回傳 `EditorKeyBehavior::Commit`，而且 `ed.display_commit()` 等於 `format!("{first}ㄅㄥˊ")`。

- [ ] **Step 2: 確認測試失敗**

Run: `cargo test --lib -- raw_zhuyin invalid_tail_is_kept`
Expected: 新測試與修改過的 `invalid_tail_is_kept` 斷言失敗（最後一項不是注音原文）。若 `raw_zhuyin_follows_invalid_pending` 的第一個斷言就失敗，表示這個鍵盤不能直接換聲調：改成先按倒退鍵再按 `3`，並在回報中說明。

- [ ] **Step 3: 實作**

1. `Entry` 加 `raw_zhuyin`，既有的四個建構處（`instant.rs` 兩處、`instant_english.rs` 兩處）填 `false`。
2. `Content` 加 `pending: Syllable` 欄位，在 `refresh_instant` 填 `self.syl.read()`，讓查無此音的注音改變時也會重新計算候選。`same_symbols` 的比較不要加入 `pending`。
3. 實作 `raw_zhuyin_entry`。在 `refresh_instant` 的 `merge_into` 之後，若它的文字跟現有任一候選都不同，就附加到最後。注意 `compute_entries` 在 `from >= full.len()` 時回傳空的清單，這時注音原文仍要附加。
4. `InstantState::sentence()`：回傳 `self.entries.first().filter(|e| !e.raw_zhuyin)`。以下三處改用它：`last_characters`（`instant.rs` 第 389 行）、`instant_final_text`、`learn_english`（`instant_english.rs` 第 386 行）。
5. `confirm_instant`：取得反白的 entry 之後、呼叫 `learn_english` 之前，若 `entry.raw_zhuyin` 為真，就 `return self.commit_text(self.confirmed_text() + &entry.text)`。

- [ ] **Step 4: 確認測試通過**

Run: `cargo test --lib`
Expected: 全部通過。

- [ ] **Step 5: 跑隨機按鍵測試**

開 6 個行程，各跑 100 組種子：

```bash
for i in 0 1 2 3 4 5; do (CHEWING_FUZZ_SEEDS="$((i*100+15)),100" cargo test --lib random_keys_keep_invariants 2>&1 | grep -E "panicked|test result" | sed "s/^/[shard $i] /") & done; wait
```

Expected: 6 個 shard 都是 `test result: ok`。

- [ ] **Step 6: Commit**

```bash
git add src/editor/instant.rs src/editor/instant_english.rs src/editor/instant_tests.rs src/editor/english_tests.rs
git commit -m "feat(editor): offer typed zhuyin as the last instant candidate"
```

### Task 2: End 跳到最後一個候選

**Files:**
- Modify: `src/editor/instant.rs`（`Move` 加 `End`；`step` 處理 `Move::End => words`；`next` 的 `SYM_END` 從「不做事」那一行移出來，改成 `shared.move_highlight(Move::End)`）
- Test: `src/editor/instant_tests.rs`

**Interfaces:**
- Consumes: Task 1 的注音原文候選（最後一項）。
- Produces: `Move::End`。

- [ ] **Step 1: 寫失敗的測試**

```rust
#[test]
fn end_jumps_to_raw_zhuyin() {
    let mut ed = instant_editor(CHINA, &[]);
    type_keys(&mut ed, "5e");
    assert_eq!(EditorKeyBehavior::Absorb, press(&mut ed, SYM_END));
    assert_eq!("ㄓㄍ", highlight_text(&ed));
    press(&mut ed, SYM_RETURN);
    assert_eq!("ㄓㄍ", ed.display_commit());
}
```

`tab_end_delete_do_nothing` 改名為 `tab_delete_do_nothing`，按鍵清單拿掉 `SYM_END`。

在 `instant.rs` 既有的 `mod tests` 加入 `step` 的單元測試：`step(0, 7, 3, 0, Move::End) == 7`、`step(4, 0, 3, 0, Move::End) == 0`。

- [ ] **Step 2: 確認測試失敗**

Run: `cargo test --lib end_jumps_to_raw_zhuyin`
Expected: 失敗（反白停在第一個候選，或 `Move::End` 不存在）。

- [ ] **Step 3: 實作 `Move::End`**（範圍如 Files 所列）

- [ ] **Step 4: 確認測試通過**

Run: `cargo test --lib`
Expected: 全部通過。

- [ ] **Step 5: Commit**

```bash
git add src/editor/instant.rs src/editor/instant_tests.rs
git commit -m "feat(editor): jump to the last instant candidate with End"
```
