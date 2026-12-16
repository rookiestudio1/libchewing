//! 以模擬按鍵的方式量測即時候選模式的準確度與速度。
//!
//! 詞表每行為「詞⇥以空格分隔的讀音」，讀音的一聲可標為 `ˉ`。`--english` 的詞表每行一個英文字。

use std::{error::Error, fs, path::Path, process::ExitCode, time::Instant};

use chewing::{
    editor::{ConversionEngineKind, Editor},
    input::{
        KeyboardEvent,
        keymap::{QWERTY_MAP, map_ascii},
        keysym::SYM_PAGEDOWN,
    },
};

const USAGE: &str = "用法：instant_eval <詞典目錄> <詞表> [--latency | --english | --mixed]";
const ZHUYIN: &str = "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦ";
const KEYS: &[u8] = b"1qaz2wsxedcrfv5tgbyhnujm8ik,9ol.0p;/-";
const TONES: &[char] = &['ˉ', 'ˊ', 'ˇ', 'ˋ', '˙'];
const TONE_KEYS: &[u8] = b" 6347";
/// 以空白鍵分開的英文句子，大寫字母代表按住 Shift。
const ENGLISH: &[&str] = &[
    "how are you",
    "thank you so much",
    "I love you",
    "he is so good",
    "do you have time",
    "see you in the meeting",
    "we need to go now",
    "please send me an email",
    "this is my new phone",
    "can you help me with this",
    "I am on the way home",
    "let us go to the office and have a meeting",
];
/// 測速用的句子，共 35 個音節。
const SENTENCES: &[&str] = &[
    "ㄨㄛ ㄐㄧㄣ ㄊㄧㄢ ㄧㄠ ㄑㄩ ㄊㄞ ㄅㄟ ㄕㄤ ㄅㄢ",
    "ㄇㄧㄥ ㄊㄧㄢ ㄒㄧㄚ ㄨ ㄙㄢ ㄉㄧㄢ ㄎㄞ ㄏㄨㄟ",
    "ㄓㄜ ㄍㄜ ㄓㄡ ㄇㄛ ㄧㄠ ㄅㄨ ㄧㄠ ㄧ ㄑㄧ ㄑㄩ ㄎㄢ ㄉㄧㄢ ㄧㄥ",
    "ㄋㄧ ㄔ ㄈㄢ ㄌㄜ ㄇㄟ",
];

#[derive(Clone, Copy)]
enum Typing {
    /// 一聲以空白鍵表示。
    Toned,
    Toneless,
    Initials,
}

impl Typing {
    fn keys(self, syllables: &[&str]) -> Vec<KeyboardEvent> {
        let mut keys = vec![];
        for syl in syllables {
            let symbols = syl.chars().filter(|ch| !TONES.contains(ch));
            let take = match self {
                Typing::Toned | Typing::Toneless => usize::MAX,
                Typing::Initials => 1,
            };
            for ch in symbols.take(take) {
                let at = ZHUYIN.chars().position(|c| c == ch).expect("不是注音符號");
                keys.push(map_ascii(&QWERTY_MAP, KEYS[at]));
            }
            if matches!(self, Typing::Toned) {
                let tone = syl
                    .chars()
                    .find_map(|ch| TONES.iter().position(|it| *it == ch));
                keys.push(map_ascii(&QWERTY_MAP, TONE_KEYS[tone.unwrap_or(0)]));
            }
        }
        keys
    }
}

fn editor(dict: &str, user: &Path) -> Result<Editor, Box<dyn Error>> {
    let mut editor = Editor::chewing(
        Some(dict.to_owned()),
        Some(user.to_string_lossy().into_owned()),
    )?;
    editor.set_editor_options(|opt| {
        opt.conversion_engine = ConversionEngineKind::FuzzyChewingEngine;
        opt.instant_candidates = true;
    });
    Ok(editor)
}

fn accuracy(editor: &mut Editor, cases: &[(&str, Vec<&str>)]) {
    for (name, typing) in [
        ("不打聲調", Typing::Toneless),
        ("只打聲母", Typing::Initials),
    ] {
        let (mut first, mut top5) = (0, 0);
        let mut missed = vec![];
        for (word, reading) in cases {
            editor.clear();
            for key in typing.keys(reading) {
                editor.process_keyevent(key);
            }
            let view = editor.instant_view().expect("即時候選沒有作用");
            let at = view.items.iter().position(|item| item == word);
            first += usize::from(at == Some(0));
            top5 += usize::from(at.is_some_and(|at| at < 5));
            if at.is_none() {
                let typed = view.preedit;
                missed.push(format!("{word}（{typed}）"));
            }
            // 翻頁不可改變內容，順便確認真實詞典下不會出錯
            editor.process_keyevent(KeyboardEvent::builder().ksym(SYM_PAGEDOWN).build());
        }
        let percent = |n: usize| 100.0 * n as f64 / cases.len() as f64;
        println!(
            "{name}\t{} 個詞\t第一名 {:.1}%\t前五名 {:.1}%",
            cases.len(),
            percent(first),
            percent(top5)
        );
        if cases.len() <= 100 && !missed.is_empty() {
            println!("  第一頁沒有：{}", missed.join("、"));
        }
    }
}

/// 英文字直接輸入時的名次。
fn english(editor: &mut Editor, words: &[&str]) {
    let (mut first, mut second) = (0, 0);
    let mut missed = vec![];
    for word in words {
        editor.clear();
        for key in word.bytes() {
            editor.process_keyevent(map_ascii(&QWERTY_MAP, key));
        }
        let view = editor.instant_view().expect("即時候選沒有作用");
        match view.items.iter().position(|item| item == word) {
            Some(0) => first += 1,
            Some(1) => second += 1,
            _ => missed.push(*word),
        }
    }
    let percent = |n: usize| 100.0 * n as f64 / words.len() as f64;
    println!(
        "英文\t{} 個字\t第一名 {:.2}%\t第二名 {:.2}%\t其他 {missed:?}",
        words.len(),
        percent(first),
        percent(second)
    );
}

/// 英文句子是否整句維持英文。單獨一個小寫字母（例如 `a`）不會當成英文。
fn sentences(editor: &mut Editor) {
    for sentence in ENGLISH {
        editor.clear();
        for key in sentence.bytes() {
            editor.process_keyevent(map_ascii(&QWERTY_MAP, key));
        }
        let shown = editor.instant_view().expect("即時候選沒有作用");
        println!("{sentence}\t→ {}", shown.items[0]);
    }
}

/// 英文字夾在兩個中文詞之間時，整句含有這個字的比例。
fn embedded(editor: &mut Editor, cases: &[(&str, Vec<&str>)], words: &[&str]) {
    for (name, typing) in [
        ("不打聲調", Typing::Toneless),
        ("只打聲母", Typing::Initials),
    ] {
        let mut missed = vec![];
        let words = || words.iter().filter(|word| word.len() >= 4);
        for (at, word) in words().enumerate() {
            editor.clear();
            let (_, before) = &cases[at * 7 % cases.len()];
            let (_, after) = &cases[at * 13 % cases.len()];
            let english = word.bytes().map(|key| map_ascii(&QWERTY_MAP, key));
            let keys = typing.keys(before).into_iter().chain(english);
            for key in keys.chain(typing.keys(after)) {
                editor.process_keyevent(key);
            }
            let view = editor.instant_view().expect("即時候選沒有作用");
            if !view.items[0].contains(word) {
                missed.push(format!("{word}→{}", view.items[0]));
            }
        }
        let total = words().count();
        println!(
            "{name}\t夾在中文之間的英文字認出 {:.2}%（{total} 個字）\t沒認出的例子：{:?}",
            100.0 * (total - missed.len()) as f64 / total as f64,
            &missed[..missed.len().min(8)]
        );
    }
}

fn has_english(editor: &Editor) -> bool {
    let view = editor.instant_view().expect("即時候選沒有作用");
    let first = view.items.first();
    first.is_some_and(|text| text.contains(|ch: char| ch.is_ascii_alphabetic()))
}

/// 輸入中文時誤認出英文的比例。
fn mixed(editor: &mut Editor, cases: &[(&str, Vec<&str>)]) {
    const SENTENCES: usize = 5000;
    for (name, typing) in [
        ("完整聲調", Typing::Toned),
        ("不打聲調", Typing::Toneless),
        ("只打聲母", Typing::Initials),
    ] {
        let (mut keys, mut flashes) = (0, 0);
        for (_, reading) in cases {
            editor.clear();
            for key in typing.keys(reading) {
                editor.process_keyevent(key);
                keys += 1;
                flashes += usize::from(has_english(editor));
            }
        }
        println!(
            "{name}\t打單一中文詞途中第一個候選含英文的按鍵 {:.3}%（{flashes}／{keys}）",
            100.0 * flashes as f64 / keys as f64
        );
        // 固定的亂數種子，每次量測的句子相同
        let mut seed = 42_u64;
        let mut pick = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            &cases[(seed >> 33) as usize % cases.len()]
        };
        let mut wrong = vec![];
        for _ in 0..SENTENCES {
            editor.clear();
            let mut sentence = String::new();
            for _ in 0..4 {
                let (word, reading) = pick();
                sentence.push_str(word);
                for key in typing.keys(reading) {
                    editor.process_keyevent(key);
                }
            }
            if has_english(editor) {
                let shown = editor.instant_view().expect("即時候選沒有作用");
                wrong.push(format!("{sentence}→{}", shown.items[0]));
            }
        }
        println!(
            "{name}\t連打 4 個中文詞誤認出英文 {:.2}%\t例：{:?}",
            100.0 * wrong.len() as f64 / SENTENCES as f64,
            &wrong[..wrong.len().min(5)]
        );
    }
}

fn latency(editor: &mut Editor) {
    const ROUNDS: usize = 20;
    let long: Vec<&str> = SENTENCES.iter().flat_map(|s| s.split(' ')).collect();
    let long = &long[..30];
    let mut after_english = vec![];
    for _ in 0..ROUNDS {
        editor.clear();
        for key in "meeting ".bytes() {
            editor.process_keyevent(map_ascii(&QWERTY_MAP, key));
        }
        let keys = Typing::Toneless.keys(&long[..22]);
        let mut times: Vec<_> = keys
            .into_iter()
            .map(|key| {
                let start = Instant::now();
                editor.process_keyevent(key);
                std::hint::black_box(editor.instant_view());
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        after_english.extend(times.split_off(times.len() - 5));
    }
    let mut english = vec![];
    for _ in 0..ROUNDS {
        for sentence in ENGLISH {
            editor.clear();
            for key in sentence.bytes() {
                let start = Instant::now();
                editor.process_keyevent(map_ascii(&QWERTY_MAP, key));
                std::hint::black_box(editor.instant_view());
                english.push(start.elapsed().as_secs_f64() * 1e3);
            }
        }
    }
    let mut type_all = |syllables: &[&str], typing: Typing| -> Vec<f64> {
        editor.clear();
        let keys = typing.keys(syllables);
        keys.into_iter()
            .map(|key| {
                let start = Instant::now();
                editor.process_keyevent(key);
                std::hint::black_box(editor.instant_view());
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect()
    };
    type_all(long, Typing::Toneless);
    type_all(long, Typing::Initials);
    let mut short = vec![];
    let mut toneless = vec![];
    let mut initials = vec![];
    for _ in 0..ROUNDS {
        for sentence in SENTENCES {
            let syllables: Vec<_> = sentence.split(' ').collect();
            short.extend(type_all(&syllables, Typing::Toneless));
        }
        let times = type_all(long, Typing::Toneless);
        toneless.extend_from_slice(&times[times.len() - 5..]);
        let times = type_all(long, Typing::Initials);
        initials.extend_from_slice(&times[times.len() - 5..]);
    }
    for (name, mut times) in [
        ("不打聲調，13 音節以內", short),
        ("不打聲調，30 音節的最後 5 鍵", toneless),
        ("只打聲母，30 音節的最後 5 鍵", initials),
        ("英文後接 22 音節的最後 5 鍵", after_english),
        ("英文句子", english),
    ] {
        times.sort_by(f64::total_cmp);
        println!(
            "{name}\t中位數 {:.1} ms\t第 95 百分位 {:.1} ms\t最大 {:.1} ms",
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times[times.len() - 1]
        );
    }
}

fn run(dict: &str, table: &str, mode: Option<&str>) -> Result<(), Box<dyn Error>> {
    let user = tempfile::tempdir()?;
    let mut editor = editor(dict, user.path())?;
    let table = fs::read_to_string(table)?;
    if mode == Some("--english") {
        let words: Vec<_> = table
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect();
        english(&mut editor, &words);
        sentences(&mut editor);
        return Ok(());
    }
    let cases: Vec<_> = table
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(word, reading)| (word, reading.split_whitespace().collect()))
        .collect();
    match mode {
        None => accuracy(&mut editor, &cases),
        Some("--latency") => latency(&mut editor),
        Some("--mixed") => {
            mixed(&mut editor, &cases);
            let words = include_str!("instant_eval_english.txt");
            let words: Vec<_> = words.lines().filter(|it| !it.starts_with('#')).collect();
            embedded(&mut editor, &cases, &words);
        }
        Some(_) => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (modes, paths): (Vec<_>, Vec<_>) = args.iter().partition(|arg| arg.starts_with("--"));
    let [dict, table] = paths[..] else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    match run(dict, table, modes.first().map(|mode| mode.as_str())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
