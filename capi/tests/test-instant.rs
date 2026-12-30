//! 即時候選模式的 C API 測試。

use std::error::Error;
use std::ffi::CStr;
use std::ffi::CString;
use std::ffi::c_char;
use std::ffi::c_int;
use std::ptr::null_mut;

use chewing_capi::globals::chewing_config_get_int;
use chewing_capi::globals::chewing_config_has_option;
use chewing_capi::globals::chewing_config_set_int;
use chewing_capi::input::chewing_handle_Default;
use chewing_capi::input::chewing_handle_Down;
use chewing_capi::input::chewing_handle_Enter;
use chewing_capi::input::chewing_handle_PageDown;
use chewing_capi::input::chewing_handle_Tab;
use chewing_capi::instant::*;
use chewing_capi::layout::KB;
use chewing_capi::layout::chewing_set_KBType;
use chewing_capi::output::chewing_commit_Check;
use chewing_capi::output::chewing_commit_String;
use chewing_capi::output::chewing_commit_preedit_buf;
use chewing_capi::output::chewing_keystroke_CheckAbsorb;
use chewing_capi::output::chewing_keystroke_CheckIgnore;
use chewing_capi::setup::ChewingContext;
use chewing_capi::setup::chewing_delete;
use chewing_capi::setup::chewing_free;
use chewing_capi::setup::chewing_new2;
use chewing_capi::userphrase::chewing_userphrase_add;
use tempfile::TempDir;
use tempfile::tempdir;

/// 使用者資料放在暫存目錄的輸入法，系統詞庫是空的，只有測試加入的詞。
struct Ime {
    ctx: *mut ChewingContext,
    _dir: TempDir,
}

impl Ime {
    fn new() -> Result<Ime, Box<dyn Error>> {
        let dir = tempdir()?;
        let sys = CString::new(dir.path().display().to_string())?;
        let user = CString::new(dir.path().join("chewing.dat").display().to_string())?;
        let ctx = unsafe { chewing_new2(sys.as_ptr(), user.as_ptr(), None, null_mut()) };
        assert!(!ctx.is_null());
        Ok(Ime { ctx, _dir: dir })
    }
    fn set(&self, name: &CStr, value: c_int) -> c_int {
        unsafe { chewing_config_set_int(self.ctx, name.as_ptr(), value) }
    }
    fn get(&self, name: &CStr) -> c_int {
        unsafe { chewing_config_get_int(self.ctx, name.as_ptr()) }
    }
}

/// 取出由程式庫配置的字串並釋放。
fn take(ptr: *mut c_char) -> String {
    assert!(!ptr.is_null());
    let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { chewing_free(ptr.cast()) };
    text
}

/// 測試加入的自訂詞（詞, 注音）。
const CHINA: &[(&str, &str)] = &[
    ("中國人", "ㄓㄨㄥ ㄍㄨㄛˊ ㄖㄣˊ"),
    ("中國", "ㄓㄨㄥ ㄍㄨㄛˊ"),
    ("中", "ㄓㄨㄥ"),
    ("國", "ㄍㄨㄛˊ"),
    ("人", "ㄖㄣˊ"),
];

/// `laude` 各鍵的注音。詞庫中沒有的音節不會被接受，英文字也就打不出來。
const LAUDE: &[(&str, &str)] = &[
    ("凹", "ㄠ"),
    ("媽", "ㄇ"),
    ("衣", "ㄧ"),
    ("科", "ㄎ"),
    ("哥", "ㄍ"),
];

impl Ime {
    /// 加入 `words` 並開啟即時候選。
    fn instant(words: &[(&str, &str)]) -> Result<Ime, Box<dyn Error>> {
        let ime = Ime::new()?;
        for (phrase, bopomofo) in words {
            let (phrase, bopomofo) = (CString::new(*phrase)?, CString::new(*bopomofo)?);
            assert_eq!(1, unsafe {
                chewing_userphrase_add(ime.ctx, phrase.as_ptr(), bopomofo.as_ptr())
            });
        }
        assert_eq!(0, ime.set(c"chewing.conversion_engine", 2));
        assert_eq!(0, ime.set(c"chewing.instant_candidates", 1));
        Ok(ime)
    }
    fn keys(&self, keys: &str) {
        for key in keys.bytes() {
            assert_eq!(0, unsafe { chewing_handle_Default(self.ctx, key as c_int) });
        }
    }
    fn preedit(&self) -> String {
        take(unsafe { chewing_instant_preedit_String(self.ctx) })
    }
    fn confirmed_len(&self) -> c_int {
        unsafe { chewing_instant_preedit_confirmedLen(self.ctx) }
    }
    fn items(&self) -> Vec<String> {
        (0..unsafe { chewing_instant_cand_Total(self.ctx) })
            .map(|i| take(unsafe { chewing_instant_cand_string_by_index(self.ctx, i) }))
            .collect()
    }
    fn highlighted(&self) -> c_int {
        unsafe { chewing_instant_cand_Current(self.ctx) }
    }
    /// 目前的頁、總頁數，以及這一頁是否有整句。
    fn page(&self) -> (c_int, c_int, c_int) {
        unsafe {
            (
                chewing_instant_cand_CurrentPage(self.ctx),
                chewing_instant_cand_TotalPage(self.ctx),
                chewing_instant_cand_hasSentence(self.ctx),
            )
        }
    }
    fn final_text(&self) -> String {
        take(unsafe { chewing_instant_final_String(self.ctx) })
    }
    fn committed(&self) -> Option<String> {
        (unsafe { chewing_commit_Check(self.ctx) } == 1)
            .then(|| take(unsafe { chewing_commit_String(self.ctx) }))
    }
}

impl Drop for Ime {
    fn drop(&mut self) {
        unsafe { chewing_delete(self.ctx) }
    }
}

#[test]
fn instant_candidates_is_an_option_and_off_by_default() -> Result<(), Box<dyn Error>> {
    let ime = Ime::new()?;
    let name = c"chewing.instant_candidates";
    assert_eq!(1, unsafe {
        chewing_config_has_option(ime.ctx, name.as_ptr())
    });
    assert_eq!(0, ime.get(name));
    assert_eq!(0, ime.set(name, 1));
    assert_eq!(1, ime.get(name));
    assert_eq!(-1, ime.set(name, 2));
    assert_eq!(1, ime.get(name));
    Ok(())
}

#[test]
fn candidates_per_row_accepts_1_to_10() -> Result<(), Box<dyn Error>> {
    let ime = Ime::new()?;
    let name = c"chewing.candidates_per_row";
    assert_eq!(1, unsafe {
        chewing_config_has_option(ime.ctx, name.as_ptr())
    });
    assert_eq!(3, ime.get(name));
    for accepted in [1, 10] {
        assert_eq!(0, ime.set(name, accepted));
        assert_eq!(accepted, ime.get(name));
    }
    for rejected in [-1, 0, 11] {
        assert_eq!(-1, ime.set(name, rejected));
        assert_eq!(10, ime.get(name));
    }
    Ok(())
}

// 以下的按鍵為標準鍵盤：5＝ㄓ、e＝ㄍ、b＝ㄖ。

#[test]
fn check_tells_whether_the_mode_is_active() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    let check = || unsafe { chewing_instant_Check(ime.ctx) };
    assert_eq!(1, check());
    // 許氏鍵盤不能省略聲調
    unsafe { chewing_set_KBType(ime.ctx, KB::Hsu as c_int) };
    assert_eq!(0, check());
    unsafe { chewing_set_KBType(ime.ctx, KB::Default as c_int) };
    assert_eq!(1, check());
    ime.set(c"chewing.conversion_engine", 1);
    assert_eq!(0, check());
    Ok(())
}

#[test]
fn bopomofo_stays_while_candidates_are_listed() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    ime.keys("5eb");
    assert_eq!("ㄓ ㄍ ㄖ", ime.preedit());
    assert_eq!(0, ime.confirmed_len());
    assert_eq!(["中國人", "中國", "中", "ㄓㄍㄖ"], ime.items()[..]);
    assert_eq!(0, ime.highlighted());
    assert_eq!((0, 1, 1), ime.page());
    Ok(())
}

#[test]
fn enter_commits_the_sentence() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    ime.keys("5eb");
    assert_eq!(None, ime.committed());
    unsafe { chewing_handle_Enter(ime.ctx) };
    assert_eq!(Some("中國人".to_owned()), ime.committed());
    assert_eq!("", ime.preedit());
    assert!(ime.items().is_empty());
    Ok(())
}

#[test]
fn enter_on_a_word_confirms_only_that_word() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    ime.keys("5eb");
    unsafe { chewing_handle_Down(ime.ctx) };
    assert_eq!(1, ime.highlighted());
    unsafe { chewing_handle_Enter(ime.ctx) };
    assert_eq!(None, ime.committed());
    assert_eq!("中國ㄖ", ime.preedit());
    assert_eq!("中國".len() as c_int, ime.confirmed_len());
    assert_eq!(["人", "ㄖ"], ime.items()[..]);
    unsafe { chewing_handle_Enter(ime.ctx) };
    assert_eq!(Some("中國人".to_owned()), ime.committed());
    Ok(())
}

#[test]
fn only_the_first_page_has_the_sentence() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    ime.set(c"chewing.candidates_per_page", 1);
    ime.keys("5eb");
    assert_eq!(["中國人", "中國"], ime.items()[..]);
    assert_eq!((0, 3, 1), ime.page());
    unsafe { chewing_handle_PageDown(ime.ctx) };
    assert_eq!(["中"], ime.items()[..]);
    assert_eq!((1, 3, 0), ime.page());
    assert_eq!(0, ime.highlighted());
    Ok(())
}

#[test]
fn index_out_of_range_is_an_empty_string() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    ime.keys("5eb");
    for index in [-1, 4, c_int::MAX] {
        let text = unsafe { chewing_instant_cand_string_by_index(ime.ctx, index) };
        assert_eq!("", take(text));
    }
    Ok(())
}

#[test]
fn interrupted_composition_leaves_characters() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    assert_eq!("", ime.final_text());
    ime.keys("5eb");
    assert_eq!("中國人", ime.final_text());
    // 只是查詢，不會結束組字
    assert_eq!("ㄓ ㄍ ㄖ", ime.preedit());
    assert_eq!(0, unsafe { chewing_commit_preedit_buf(ime.ctx) });
    assert_eq!(Some("中國人".to_owned()), ime.committed());
    assert_eq!("", ime.preedit());
    Ok(())
}

#[test]
fn long_preedit_is_not_truncated() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    let typed = 30;
    ime.keys(&"5j/".repeat(typed));
    assert_eq!(vec!["ㄓㄨㄥ"; typed].join(" "), ime.preedit());
    Ok(())
}

#[test]
fn shifted_letter_starts_an_english_word() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(LAUDE)?;
    let accepts = || unsafe { chewing_instant_acceptsEnglish(ime.ctx) };
    assert_eq!(1, accepts());
    ime.keys("Claude");
    assert_eq!("Claude", ime.items()[0]);
    unsafe { chewing_handle_Enter(ime.ctx) };
    assert_eq!(Some("Claude".to_owned()), ime.committed());
    ime.set(c"chewing.instant_candidates", 0);
    assert_eq!(0, accepts());
    Ok(())
}

#[test]
fn everything_is_empty_when_the_mode_is_off() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    ime.set(c"chewing.instant_candidates", 0);
    ime.keys("5eb");
    assert_eq!(0, unsafe { chewing_instant_Check(ime.ctx) });
    assert_eq!("", ime.preedit());
    assert_eq!(0, ime.confirmed_len());
    assert!(ime.items().is_empty());
    assert_eq!(-1, ime.highlighted());
    assert_eq!((0, 0, 0), ime.page());
    assert_eq!("", ime.final_text());
    Ok(())
}

#[test]
fn null_context_is_an_error() {
    let ctx = null_mut();
    unsafe {
        assert_eq!(-1, chewing_instant_Check(ctx));
        assert_eq!(-1, chewing_instant_acceptsEnglish(ctx));
        assert_eq!(-1, chewing_instant_preedit_confirmedLen(ctx));
        assert_eq!(-1, chewing_instant_cand_Total(ctx));
        assert_eq!(-1, chewing_instant_cand_Current(ctx));
        assert_eq!(-1, chewing_instant_cand_CurrentPage(ctx));
        assert_eq!(-1, chewing_instant_cand_TotalPage(ctx));
        assert_eq!(-1, chewing_instant_cand_hasSentence(ctx));
        assert_eq!("", take(chewing_instant_preedit_String(ctx)));
        assert_eq!("", take(chewing_instant_final_String(ctx)));
        assert_eq!("", take(chewing_instant_cand_string_by_index(ctx, 0)));
    }
}

/// 內建的小詞庫沒有語言模型，只確認參數的處理；預測的內容由核心的測試檢查。
#[test]
fn predict_next_accepts_any_argument() -> Result<(), Box<dyn Error>> {
    let ime = Ime::new()?;
    let predict = |ctx, context: *const c_char, limit| {
        take(unsafe { chewing_predict_next_String(ctx, context, limit) })
    };
    assert_eq!("", predict(null_mut(), c"位元".as_ptr(), 5));
    assert_eq!("", predict(ime.ctx, std::ptr::null(), 5));
    assert_eq!("", predict(ime.ctx, c"\xff".as_ptr(), 5));
    assert_eq!("", predict(ime.ctx, c"位元".as_ptr(), -1));
    assert_eq!("", predict(ime.ctx, c"位元".as_ptr(), 0));
    assert_eq!("", predict(ime.ctx, c"位元".as_ptr(), 5));
    Ok(())
}

/// 前端依這兩個函式決定按鍵要不要交給應用程式。
#[test]
fn keys_reach_the_application_only_when_nothing_is_typed() -> Result<(), Box<dyn Error>> {
    let ime = Ime::instant(CHINA)?;
    let ignored = || unsafe {
        (
            chewing_keystroke_CheckIgnore(ime.ctx),
            chewing_keystroke_CheckAbsorb(ime.ctx),
        )
    };
    let keys = [
        chewing_handle_Down,
        chewing_handle_PageDown,
        chewing_handle_Tab,
    ];
    for key in keys.into_iter().chain([chewing_handle_Enter as _]) {
        unsafe { key(ime.ctx) };
        assert_eq!((1, 0), ignored());
    }
    ime.keys("5eb");
    for key in keys {
        unsafe { key(ime.ctx) };
        assert_eq!((0, 1), ignored());
    }
    // 送出時兩者都不成立，由 chewing_commit_Check 判斷
    unsafe { chewing_handle_Enter(ime.ctx) };
    assert_eq!(0, ignored().0);
    Ok(())
}
