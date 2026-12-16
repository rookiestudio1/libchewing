//! 以模擬按鍵的方式量測即時候選模式的準確度與速度。
//!
//! 詞表每行為「詞⇥以空格分隔的讀音」，讀音的一聲可標為 `ˉ`。

use std::{error::Error, fs, path::Path, process::ExitCode, time::Instant};

use chewing::{
    editor::{ConversionEngineKind, Editor},
    input::{
        KeyboardEvent,
        keymap::{QWERTY_MAP, map_ascii},
        keysym::SYM_PAGEDOWN,
    },
};

const USAGE: &str = "用法：instant_eval <詞典目錄> <詞表.tsv> [--latency]";
const ZHUYIN: &str = "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦ";
const KEYS: &[u8] = b"1qaz2wsxedcrfv5tgbyhnujm8ik,9ol.0p;/-";
const TONES: &[char] = &['ˉ', 'ˊ', 'ˇ', 'ˋ', '˙'];
/// 測速用的句子，共 35 個音節。
const SENTENCES: &[&str] = &[
    "ㄨㄛ ㄐㄧㄣ ㄊㄧㄢ ㄧㄠ ㄑㄩ ㄊㄞ ㄅㄟ ㄕㄤ ㄅㄢ",
    "ㄇㄧㄥ ㄊㄧㄢ ㄒㄧㄚ ㄨ ㄙㄢ ㄉㄧㄢ ㄎㄞ ㄏㄨㄟ",
    "ㄓㄜ ㄍㄜ ㄓㄡ ㄇㄛ ㄧㄠ ㄅㄨ ㄧㄠ ㄧ ㄑㄧ ㄑㄩ ㄎㄢ ㄉㄧㄢ ㄧㄥ",
    "ㄋㄧ ㄔ ㄈㄢ ㄌㄜ ㄇㄟ",
];

#[derive(Clone, Copy)]
enum Typing {
    Toneless,
    Initials,
}

impl Typing {
    fn keys(self, syllables: &[&str]) -> Vec<KeyboardEvent> {
        let mut keys = vec![];
        for syl in syllables {
            let symbols = syl.chars().filter(|ch| !TONES.contains(ch));
            let take = match self {
                Typing::Toneless => usize::MAX,
                Typing::Initials => 1,
            };
            for ch in symbols.take(take) {
                let at = ZHUYIN.chars().position(|c| c == ch).expect("不是注音符號");
                keys.push(map_ascii(&QWERTY_MAP, KEYS[at]));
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

fn latency(editor: &mut Editor) {
    const ROUNDS: usize = 20;
    let long: Vec<&str> = SENTENCES.iter().flat_map(|s| s.split(' ')).collect();
    let long = &long[..30];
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

fn run(dict: &str, table: &str, measure: bool) -> Result<(), Box<dyn Error>> {
    let user = tempfile::tempdir()?;
    let mut editor = editor(dict, user.path())?;
    if measure {
        latency(&mut editor);
        return Ok(());
    }
    let table = fs::read_to_string(table)?;
    let cases: Vec<_> = table
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(word, reading)| (word, reading.split_whitespace().collect()))
        .collect();
    accuracy(&mut editor, &cases);
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (measure, paths): (Vec<_>, Vec<_>) = args.iter().partition(|arg| *arg == "--latency");
    let [dict, table] = paths[..] else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    match run(dict, table, !measure.is_empty()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
