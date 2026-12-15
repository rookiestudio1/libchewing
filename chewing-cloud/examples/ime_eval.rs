//! 以固定題庫比較本機引擎與 Google 引擎的用字正確率。
//!
//! 會把題庫的讀音傳送給 Google，不包含任何使用者資料。

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::Write,
    path::PathBuf,
    process::ExitCode,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use chewing::{
    conversion::{Outcome, remote::RemoteRequest},
    dictionary::{LookupStrategy, StringTable},
    editor::{ConversionEngineKind, Editor},
    input::{
        KeyboardEvent,
        keycode::KEY_ENTER,
        keymap::{QWERTY_MAP, map_ascii},
        keysym::SYM_RETURN,
    },
    lm::StaticDict,
    zhuyin::Syllable,
};
use chewing_cloud::{Fetcher, GoogleClient, GoogleClientConfig};

const USAGE: &str =
    "用法：ime_eval --dict <目錄> [--cases <tsv>] [--check | --live | --latency] [--verbose]";

struct Args {
    dict: PathBuf,
    cases: PathBuf,
    check: bool,
    live: bool,
    latency: bool,
    verbose: bool,
}

struct Case {
    sentence: String,
    zhuyin: Vec<String>,
}

fn parse_args() -> Option<Args> {
    let mut dict = None;
    let mut cases = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/testdata/ime_eval.tsv"
    ));
    let (mut check, mut live, mut latency, mut verbose) = (false, false, false, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dict" => dict = Some(PathBuf::from(args.next()?)),
            "--cases" => cases = PathBuf::from(args.next()?),
            "--check" => check = true,
            "--live" => live = true,
            "--latency" => latency = true,
            "--verbose" => verbose = true,
            _ => return None,
        }
    }
    Some(Args {
        dict: dict?,
        cases,
        check,
        live,
        latency,
        verbose,
    })
}

fn load_cases(args: &Args) -> Vec<Case> {
    std::fs::read_to_string(&args.cases)
        .expect("無法讀取題庫")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (sentence, zhuyin) = line.split_once('\t').expect("每行應為「句子\\t注音」");
            Case {
                sentence: sentence.into(),
                zhuyin: zhuyin.split(' ').map(String::from).collect(),
            }
        })
        .collect()
}

/// 確認每個字在系統詞庫中確實有題庫標示的讀音，回傳不符的筆數。
fn check(args: &Args, cases: &[Case]) -> usize {
    let words = StringTable::open(args.dict.join("static_words.bin")).expect("無法開啟字串表");
    let dict = StaticDict::open(args.dict.join("static_dict.bin")).expect("無法開啟詞庫");
    let mut errors = 0;
    for case in cases {
        let chars: Vec<String> = case.sentence.chars().map(String::from).collect();
        if chars.len() != case.zhuyin.len() {
            println!("字數不符：{}", case.sentence);
            errors += 1;
            continue;
        }
        for (ch, zhuyin) in chars.iter().zip(&case.zhuyin) {
            let known = zhuyin.parse::<Syllable>().is_ok_and(|syl| {
                let wid = words.get_wid(ch);
                dict.lookup(&[syl], LookupStrategy::Standard)
                    .iter()
                    .any(|entry| Some(entry.wid) == wid)
            });
            if !known {
                println!("讀音不符：{} 的 {ch} 標為 {zhuyin}", case.sentence);
                errors += 1;
            }
        }
    }
    errors
}

fn main() -> ExitCode {
    // 以 RUST_LOG=chewing_cloud=debug 查看每次查詢的耗時與失敗原因
    let start = Instant::now();
    env_logger::Builder::from_default_env()
        .format(move |buf, record| {
            if chewing_cloud::is_log_safe(record.metadata()) {
                writeln!(buf, "{:?} {}", start.elapsed(), record.args())?;
            }
            Ok(())
        })
        .init();
    let Some(args) = parse_args() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let cases = load_cases(&args);
    if args.check {
        let errors = check(&args, &cases);
        println!("{} 句，{errors} 筆不符", cases.len());
        return if errors == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.live {
        return live(&args, &cases);
    }
    if args.latency {
        return latency(&args, &cases);
    }
    evaluate(&args, &cases)
}

/// 注音符號在標準鍵盤上的按鍵。
fn keys_of(zhuyin: &str, with_tone: bool) -> String {
    const SYMBOLS: &str =
        "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦˇˋˊ˙";
    const KEYS: &str = "1qaz2wsxedcrfv5tgbyhnujm8ik,9ol.0p;/-3467";
    let map: HashMap<char, char> = SYMBOLS.chars().zip(KEYS.chars()).collect();
    let is_tone = |ch: &char| "ˇˋˊ˙".contains(*ch);
    let mut keys: String = zhuyin
        .chars()
        .filter(|ch| with_tone || !is_tone(ch))
        .map(|ch| map[&ch])
        .collect();
    if with_tone && !zhuyin.contains(|ch| is_tone(&ch)) {
        // 一聲以空白鍵結束
        keys.push(' ');
    }
    keys
}

fn type_keys(editor: &mut Editor, keys: &str) {
    for key in keys.bytes() {
        editor.process_keyevent(map_ascii(&QWERTY_MAP, key));
    }
}

fn new_editor(args: &Args, user: &tempfile::TempDir, kind: ConversionEngineKind) -> Editor {
    let mut editor = Editor::chewing(
        Some(args.dict.to_string_lossy().into_owned()),
        Some(user.path().to_string_lossy().into_owned()),
    )
    .expect("無法建立編輯器");
    editor.set_editor_options(|opt| {
        opt.conversion_engine = kind;
        // 避免前面的題目影響後面
        opt.disable_auto_learn_phrase = true;
        opt.auto_learn_user_history = false;
    });
    editor
}

/// 讀音完全相同、無法由輸入法分辨的代名詞視為相同。
fn normalize(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '她' | '它' | '牠' | '祂' => '他',
            '妳' => '你',
            ch => ch,
        })
        .collect()
}

#[derive(Default)]
struct Score {
    sentences: usize,
    chars: usize,
    wrong: Vec<(String, String)>,
}

impl Score {
    fn add(&mut self, expected: &str, actual: &str) {
        let (expected, actual) = (normalize(expected), normalize(actual));
        if expected == actual {
            self.sentences += 1;
        } else {
            self.wrong.push((expected.clone(), actual.clone()));
        }
        self.chars += expected
            .chars()
            .zip(actual.chars())
            .filter(|(a, b)| a == b)
            .count();
    }
}

fn text_of(outcome: &Outcome) -> String {
    outcome.intervals.iter().map(|it| &*it.text).collect()
}

fn evaluate(args: &Args, cases: &[Case]) -> ExitCode {
    let user = tempfile::tempdir().expect("無法建立暫存目錄");
    let fetcher = Fetcher::new(&GoogleClientConfig::default());
    let cache: RefCell<HashMap<RemoteRequest, Option<String>>> = RefCell::default();
    let failures = Cell::new(0);
    let fetch = |req: &RemoteRequest| -> Option<String> {
        if let Some(text) = cache.borrow().get(req) {
            return text.clone();
        }
        thread::sleep(Duration::from_millis(50));
        let text = fetcher.fetch(req).unwrap_or_else(|error| {
            eprintln!("查詢失敗：{error:?}");
            failures.set(failures.get() + 1);
            None
        });
        cache.borrow_mut().insert(req.clone(), text.clone());
        text
    };

    let total_chars: usize = cases.iter().map(|c| c.zhuyin.len()).sum();
    println!("題數 {}，字數 {total_chars}\n", cases.len());
    println!("| 輸入方式 | 引擎 | 整句全對 | 單字正確 |");
    println!("|---|---|---|---|");
    let mut details = vec![];
    for (label, with_tone, local) in [
        ("有聲調", true, ConversionEngineKind::ChewingEngine),
        ("無聲調", false, ConversionEngineKind::FuzzyChewingEngine),
    ] {
        let mut local_editor = new_editor(args, &user, local);
        let mut google_editor = new_editor(args, &user, ConversionEngineKind::GoogleEngine);
        let (mut local_score, mut google_score) = (Score::default(), Score::default());
        for case in cases {
            let mut keys: String = case.zhuyin.iter().map(|z| keys_of(z, with_tone)).collect();
            if !with_tone {
                keys.push(' ');
            }
            local_editor.clear();
            type_keys(&mut local_editor, &keys);
            local_score.add(&case.sentence, &local_editor.display());
            google_editor.clear();
            type_keys(&mut google_editor, &keys);
            let outcomes = google_editor.evaluate_remote(&fetch);
            google_score.add(
                &case.sentence,
                &outcomes.first().map(text_of).unwrap_or_default(),
            );
        }
        for (engine, score) in [
            (format!("{local:?}"), local_score),
            ("GoogleEngine".to_owned(), google_score),
        ] {
            println!(
                "| {label} | {engine} | {} ({:.1}%) | {} ({:.1}%) |",
                score.sentences,
                score.sentences as f64 * 100.0 / cases.len() as f64,
                score.chars,
                score.chars as f64 * 100.0 / total_chars as f64,
            );
            details.push((label, engine, score.wrong));
        }
    }
    println!("\n查詢失敗 {} 次", failures.get());
    if args.verbose {
        for (label, engine, wrong) in details {
            println!("\n### {label}，{engine}，答錯 {} 句\n", wrong.len());
            for (expected, actual) in wrong {
                println!("- {expected} → {actual}");
            }
        }
    }
    if failures.get() == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn press_enter(editor: &mut Editor) {
    let enter = KeyboardEvent::builder()
        .code(KEY_ENTER)
        .ksym(SYM_RETURN)
        .build();
    editor.process_keyevent(enter);
}

/// 以非同步用戶端走完實際的輸入流程：逐鍵輸入、收到通知就套用、按 Enter 送出。
fn live(args: &Args, cases: &[Case]) -> ExitCode {
    const MAX_WAIT: Duration = Duration::from_secs(2);
    const QUIET: Duration = Duration::from_millis(600);

    let user = tempfile::tempdir().expect("無法建立暫存目錄");
    let mut mismatched = 0;
    println!("| 輸入方式 | 整句全對 | 單字正確 | 沒有收到結果 |");
    println!("|---|---|---|---|");
    let mut details = vec![];
    for (label, with_tone) in [("有聲調", true), ("無聲調", false)] {
        let mut editor = new_editor(args, &user, ConversionEngineKind::GoogleEngine);
        let (notify, notified) = mpsc::channel();
        let client = GoogleClient::new(GoogleClientConfig::default(), move || {
            let _ = notify.send(());
        });
        editor.set_remote_converter(Some(Box::new(client)));
        let (mut score, mut unanswered) = (Score::default(), 0);
        for case in cases {
            let keys: String = case.zhuyin.iter().map(|z| keys_of(z, with_tone)).collect();
            type_keys(&mut editor, &keys);
            if editor.entering_syllable() {
                // 第一次 Enter 只把最後一個音節轉成字
                press_enter(&mut editor);
            }
            let start = Instant::now();
            let mut answered = false;
            while start.elapsed() < MAX_WAIT {
                let wait = if answered { QUIET } else { MAX_WAIT };
                if notified.recv_timeout(wait).is_err() {
                    break;
                }
                answered |= editor.remote_pending();
                editor.apply_remote();
            }
            unanswered += usize::from(!answered);
            let shown = editor.display();
            press_enter(&mut editor);
            if editor.display_commit() != shown {
                println!("送出與畫面不同：{shown} → {}", editor.display_commit());
                mismatched += 1;
            }
            score.add(&case.sentence, &shown);
        }
        println!(
            "| {label} | {} | {} | {unanswered} |",
            score.sentences, score.chars
        );
        details.push((label, score.wrong));
    }
    println!("\n送出與畫面不同 {mismatched} 句");
    if args.verbose {
        for (label, wrong) in details {
            println!("\n### {label}，答錯 {} 句\n", wrong.len());
            for (expected, actual) in wrong {
                println!("- {expected} → {actual}");
            }
        }
    }
    if mismatched == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// 比較每次按鍵的處理時間，包含取得顯示內容。
fn latency(args: &Args, cases: &[Case]) -> ExitCode {
    /// 按鍵間隔，比一般人打字快，同時避免對端點送出過多請求。
    const KEY_INTERVAL: Duration = Duration::from_millis(30);
    const CASES: usize = 60;

    let user = tempfile::tempdir().expect("無法建立暫存目錄");
    let offline = GoogleClientConfig {
        endpoint: "http://127.0.0.1:9/request".into(),
        ..GoogleClientConfig::default()
    };
    println!("| 引擎 | 中位數 (ms) | 第 95 百分位 (ms) | 最大 (ms) |");
    println!("|---|---|---|---|");
    for (label, kind, config) in [
        (
            "本機模糊引擎",
            ConversionEngineKind::FuzzyChewingEngine,
            None,
        ),
        (
            "Google，已連線",
            ConversionEngineKind::GoogleEngine,
            Some(GoogleClientConfig::default()),
        ),
        (
            "Google，斷網",
            ConversionEngineKind::GoogleEngine,
            Some(offline),
        ),
    ] {
        let mut editor = new_editor(args, &user, kind);
        if let Some(config) = config {
            editor.set_remote_converter(Some(Box::new(GoogleClient::new(config, || {}))));
        }
        let mut times = vec![];
        for case in cases.iter().take(CASES) {
            editor.clear();
            let keys: String = case.zhuyin.iter().map(|z| keys_of(z, false)).collect();
            for key in keys.bytes() {
                thread::sleep(KEY_INTERVAL);
                let start = Instant::now();
                editor.apply_remote();
                editor.process_keyevent(map_ascii(&QWERTY_MAP, key));
                let _ = editor.display();
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "| {label} | {:.2} | {:.2} | {:.2} |",
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times[times.len() - 1]
        );
    }
    ExitCode::SUCCESS
}
