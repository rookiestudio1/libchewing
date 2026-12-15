//! 遠端轉換相關測試共用的資料。

use crate::{
    conversion::{Composition, Symbol},
    dictionary::{StringTable, StringTableBuilder, WordVariant},
    lm::{StaticDict, StaticDictBuilder, StaticDictEntry},
    zhuyin::Syllable,
};

/// 將以空白分隔的注音轉成音節。
pub(crate) fn syllables(zhuyin: &str) -> Vec<Syllable> {
    zhuyin
        .split_whitespace()
        .map(|s| s.parse().expect("測試資料的注音有誤"))
        .collect()
}

/// 以（詞, 注音）建立測試用的系統詞庫。
pub(crate) fn words(entries: &[(&str, &str)]) -> (StringTable, StaticDict) {
    let mut builder = StringTableBuilder::new();
    for (word, _) in entries {
        builder.insert(word);
    }
    // 詞數極少時完美雜湊可能永遠找不到解，加上用不到的詞避開
    for i in 0..32 {
        builder.insert(&format!("#{i}"));
    }
    let string_table = builder.build();
    let mut dict = StaticDictBuilder::new();
    for (word, zhuyin) in entries {
        dict.insert(
            &syllables(zhuyin),
            StaticDictEntry {
                wid: string_table.get_wid(word).expect("剛加入的詞"),
                variant: WordVariant::Primary,
            },
        );
    }
    (string_table, dict.build())
}

/// 以空白分隔的注音與符號建立組字內容。不是注音的部分視為直接輸入的符號。
pub(crate) fn composition(input: &str) -> Composition {
    let mut comp = Composition::new();
    for part in input.split_whitespace() {
        comp.push(match part.parse::<Syllable>() {
            Ok(syl) => Symbol::from(syl),
            Err(_) => Symbol::Grapheme(part.to_owned()),
        });
    }
    comp
}
