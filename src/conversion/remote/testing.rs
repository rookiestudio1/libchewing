//! 遠端轉換相關測試共用的資料。

use crate::{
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
