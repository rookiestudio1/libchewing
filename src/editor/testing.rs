//! 編輯器測試共用的資料。

use crate::{
    dictionary::{StringTable, StringTableBuilder, WordVariant},
    lm::{StaticDict, StaticDictBuilder, StaticDictEntry},
    zhuyin::Syllable,
};

/// 將以空白分隔的注音轉成音節。
pub(super) fn syllables(zhuyin: &str) -> Vec<Syllable> {
    zhuyin
        .split_whitespace()
        .map(|s| s.parse().expect("測試資料的注音有誤"))
        .collect()
}

/// 以（詞, 注音）建立測試用的系統詞庫。
pub(super) fn words(entries: &[(&str, &str)]) -> (StringTable, StaticDict) {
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

/// 固定種子的簡單亂數，讓失敗可以重現。
pub(super) struct Lcg(pub(super) u64);

impl Lcg {
    pub(super) fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
}
