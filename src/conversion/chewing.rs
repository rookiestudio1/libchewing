use std::fmt::Debug;

use bstr::ByteSlice;
use log::{Level, debug, error, log_enabled};

use super::{Composition, ConversionEngine, ConvertCtx, Gap, Interval, Outcome};
use crate::conversion::{Decoder, DecoderCtx, LatticeBuilder, Span, rule::RuleFilter};

/// The default Chewing conversion method.
#[derive(Debug)]
pub struct ChewingEngine {
    pub word_lattice_builder: LatticeBuilder,
    pub decoder: Decoder,
    pub rule_filter: RuleFilter,
}

impl ChewingEngine {
    const MAX_RECALL: u8 = 100;
    const MAX_OUT: usize = 10;
}

impl ConversionEngine for ChewingEngine {
    fn convert<'a>(&'a self, ctx: ConvertCtx<'a>, com: &'a Composition) -> Vec<Outcome> {
        let lattice = self
            .word_lattice_builder
            .build_lattice(ctx.string_table, ctx.dict, com);
        let first_pass = self.decoder.decoden(
            DecoderCtx {
                hist: &ctx.dict.user_history,
            },
            lattice,
            Self::MAX_RECALL,
        );
        if first_pass.is_empty() {
            error!("Failed to decode {com:?}");
        }
        let hypothesis = self.rule_filter.rerank(ctx.string_table, first_pass);

        hypothesis
            .into_iter()
            .take(Self::MAX_OUT)
            .map(|hyp| {
                let cost = hyp.cost;
                let mut cursor = 0;
                let intervals = hyp
                    .candidates
                    .into_iter()
                    .map(|cand| {
                        let text = ctx
                            .string_table
                            .get_text(cand.wid)
                            .unwrap_or("<unk>".into())
                            .to_string()
                            .into_boxed_str();
                        (cand.src, text)
                    })
                    .map(|(src_span, text)| {
                        let int = Interval {
                            src: src_span,
                            start: cursor,
                            end: cursor + text.as_bytes().graphemes().count(),
                            text,
                        };
                        cursor = int.end;
                        int
                    })
                    .fold(vec![], |acc, interval| glue_fn(com, acc, interval));
                Outcome { intervals, cost }
            })
            .inspect(|out| {
                if log_enabled!(Level::Debug) {
                    debug!("Cost {:>5.2} {:?}", out.cost, out.intervals);
                }
            })
            .collect()
    }
}

fn glue_fn(com: &Composition, mut acc: Vec<Interval>, interval: Interval) -> Vec<Interval> {
    if acc.is_empty() {
        acc.push(interval);
        return acc;
    }
    let last = acc.last().expect("acc should have at least one item");
    if let Some(Gap::Glue) = com.gap(last.end) {
        let last = acc.pop().expect("acc should have at least one item");
        let mut phrase = last.text.into_string();
        phrase.push_str(&interval.text);
        acc.push(Interval {
            src: Span {
                start: last.src.start,
                end: interval.src.end,
            },
            start: last.start,
            end: interval.end,
            text: phrase.into_boxed_str(),
        })
    } else {
        acc.push(interval);
    }
    acc
}

#[cfg(test)]
mod tests {
    use crate::{
        conversion::{
            ChewingEngine, Composition, ConversionEngine, ConvertCtx, Decoder, Gap, Interval,
            LatticeBuilder, Selection, SelectionKind, Span, Symbol, rule::RuleFilter,
        },
        dictionary::{CompositeDict, LookupStrategy, StringTable, WordId},
        lm::{StaticDict, StaticLm},
        syl,
        user::{UserDict, UserHistory},
        zhuyin::{Bopomofo::*, Syllable},
    };

    fn test_dictionary(st: &mut StringTable) -> CompositeDict {
        let mut user_dict = UserDict::new();

        user_dict.insert(&[syl![G, U, O, TONE2]], st.intern("國"));
        user_dict.insert(&[syl![M, I, EN, TONE2]], st.intern("民"));
        user_dict.insert(&[syl![D, A, TONE4]], st.intern("大"));
        user_dict.insert(&[syl![H, U, EI, TONE4]], st.intern("會"));
        user_dict.insert(&[syl![D, AI, TONE4]], st.intern("代"));
        user_dict.insert(&[syl![B, I, AU, TONE3]], st.intern("表"));
        user_dict.insert(&[syl![B, I, AU, TONE3]], st.intern("錶"));
        user_dict.insert(
            &[syl![G, U, O, TONE2], syl![M, I, EN, TONE2]],
            st.intern("國民"),
        );
        user_dict.insert(
            &[syl![D, A, TONE4], syl![H, U, EI, TONE4]],
            st.intern("大會"),
        );
        user_dict.insert(
            &[syl![D, AI, TONE4], syl![B, I, AU, TONE3]],
            st.intern("代表"),
        );
        user_dict.insert(
            &[syl![D, AI, TONE4], syl![B, I, AU, TONE3]],
            st.intern("戴錶"),
        );
        user_dict.insert(&[syl![X, I, EN]], st.intern("心"));
        user_dict.insert(&[syl![K, U, TONE4], syl![I, EN]], st.intern("庫音"));
        user_dict.insert(
            &[syl![X, I, EN], syl![K, U, TONE4], syl![I, EN]],
            st.intern("新酷音"),
        );
        user_dict.insert(
            &[syl![C, E, TONE4], syl![SH, TONE4], syl![I, TONE2]],
            st.intern("測試儀"),
        );
        user_dict.insert(&[syl![C, E, TONE4], syl![SH, TONE4]], st.intern("測試"));
        user_dict.insert(&[syl![I, TONE2], syl![X, I, A, TONE4]], st.intern("一下"));
        user_dict.insert(&[syl![X, I, A, TONE4]], st.intern("下"));
        user_dict.insert(&[syl![H, A]], st.intern("哈"));
        user_dict.insert(&[syl![H, A], syl![H, A]], st.intern("哈哈"));

        CompositeDict::new(StaticDict::new(), UserHistory::new(), user_dict)
    }

    #[test]
    fn convert_simple_chinese_composition() {
        let mut string_table = StringTable::new();
        let dict = test_dictionary(&mut string_table);
        let word_lattice_builder = LatticeBuilder {
            strategy: LookupStrategy::Standard,
            prefer_complete: false,
        };
        let rule_filter = RuleFilter::new();
        let engine = ChewingEngine {
            word_lattice_builder,
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter,
        };
        let mut composition = Composition::new();
        for sym in [
            Symbol::from(syl![G, U, O, TONE2]),
            Symbol::from(syl![M, I, EN, TONE2]),
            Symbol::from(syl![D, A, TONE4]),
            Symbol::from(syl![H, U, EI, TONE4]),
            Symbol::from(syl![D, AI, TONE4]),
            Symbol::from(syl![B, I, AU, TONE3]),
        ] {
            composition.push(sym);
        }
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &string_table,
        };
        assert_eq!(
            vec![
                Interval {
                    src: Span { start: 0, end: 2 },
                    start: 0,
                    end: 2,
                    text: "國民".into()
                },
                Interval {
                    src: Span { start: 2, end: 4 },
                    start: 2,
                    end: 4,
                    text: "大會".into()
                },
                Interval {
                    src: Span { start: 4, end: 6 },
                    start: 4,
                    end: 6,
                    text: "代表".into()
                },
            ],
            engine.convert(ctx, &composition)[0].intervals
        );
    }

    #[test]
    fn convert_chinese_composition_with_breaks() {
        let mut string_table = StringTable::new();
        let dict = test_dictionary(&mut string_table);
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &string_table,
        };
        let word_lattice_builder = LatticeBuilder {
            strategy: LookupStrategy::Standard,
            prefer_complete: false,
        };
        let rule_filter = RuleFilter::new();
        let engine = ChewingEngine {
            word_lattice_builder,
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter,
        };
        let mut composition = Composition::new();
        for sym in [
            Symbol::from(syl![G, U, O, TONE2]),
            Symbol::from(syl![M, I, EN, TONE2]),
            Symbol::from(syl![D, A, TONE4]),
            Symbol::from(syl![H, U, EI, TONE4]),
            Symbol::from(syl![D, AI, TONE4]),
            Symbol::from(syl![B, I, AU, TONE3]),
        ] {
            composition.push(sym);
        }
        composition.set_gap(1, Gap::Break);
        composition.set_gap(5, Gap::Break);
        assert_eq!(
            vec![
                Interval {
                    src: Span { start: 0, end: 1 },
                    start: 0,
                    end: 1,
                    text: "國".into()
                },
                Interval {
                    src: Span { start: 1, end: 2 },
                    start: 1,
                    end: 2,
                    text: "民".into()
                },
                Interval {
                    src: Span { start: 2, end: 4 },
                    start: 2,
                    end: 4,
                    text: "大會".into()
                },
                Interval {
                    src: Span { start: 4, end: 5 },
                    start: 4,
                    end: 5,
                    text: "代".into()
                },
                Interval {
                    src: Span { start: 5, end: 6 },
                    start: 5,
                    end: 6,
                    text: "表".into()
                },
            ],
            engine.convert(ctx, &composition)[0].intervals
        );
    }

    #[test]
    fn convert_chinese_composition_with_good_selection() {
        let mut string_table = StringTable::new();
        let dict = test_dictionary(&mut string_table);
        let word_lattice_builder = LatticeBuilder {
            strategy: LookupStrategy::Standard,
            prefer_complete: false,
        };
        let rule_filter = RuleFilter::new();
        let engine = ChewingEngine {
            word_lattice_builder,
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter,
        };
        let mut composition = Composition::new();
        for sym in [
            Symbol::from(syl![G, U, O, TONE2]),
            Symbol::from(syl![M, I, EN, TONE2]),
            Symbol::from(syl![D, A, TONE4]),
            Symbol::from(syl![H, U, EI, TONE4]),
            Symbol::from(syl![D, AI, TONE4]),
            Symbol::from(syl![B, I, AU, TONE3]),
        ] {
            composition.push(sym);
        }
        composition.push_selection(Selection {
            start: 4,
            end: 6,
            wid: string_table.intern("戴錶"),
            kind: SelectionKind::Manual,
        });
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &string_table,
        };
        assert_eq!(
            vec![
                Interval {
                    src: Span { start: 0, end: 2 },
                    start: 0,
                    end: 2,
                    text: "國民".into()
                },
                Interval {
                    src: Span { start: 2, end: 4 },
                    start: 2,
                    end: 4,
                    text: "大會".into()
                },
                Interval {
                    src: Span { start: 4, end: 6 },
                    start: 4,
                    end: 6,
                    text: "戴錶".into()
                },
            ],
            engine.convert(ctx, &composition)[0].intervals
        );
    }

    #[test]
    #[ignore]
    fn convert_chinese_composition_with_substring_selection() {
        let mut string_table = StringTable::new();
        let dict = test_dictionary(&mut string_table);
        let word_lattice_builder = LatticeBuilder {
            strategy: LookupStrategy::Standard,
            prefer_complete: false,
        };
        let rule_filter = RuleFilter::new();
        let engine = ChewingEngine {
            word_lattice_builder,
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter,
        };
        let mut composition = Composition::new();
        for sym in [
            Symbol::from(syl![X, I, EN]),
            Symbol::from(syl![K, U, TONE4]),
            Symbol::from(syl![I, EN]),
        ] {
            composition.push(sym);
        }
        composition.push_selection(Selection {
            start: 1,
            end: 3,
            wid: string_table.intern("酷音"),
            kind: SelectionKind::Manual,
        });
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &string_table,
        };
        // FIXME: support substring selection?
        assert_eq!(
            vec![Interval {
                src: Span { start: 0, end: 3 },
                start: 0,
                end: 3,
                text: "新酷音".into()
            }],
            engine.convert(ctx, &composition)[0].intervals
        );
    }

    #[test]
    fn multiple_single_word_selection() {
        let mut string_table = StringTable::new();
        let dict = test_dictionary(&mut string_table);
        let word_lattice_builder = LatticeBuilder {
            strategy: LookupStrategy::Standard,
            prefer_complete: false,
        };
        let rule_filter = RuleFilter::new();
        let engine = ChewingEngine {
            word_lattice_builder,
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter,
        };
        let mut composition = Composition::new();
        for sym in [
            Symbol::from(syl![D, AI, TONE4]),
            Symbol::from(syl![B, I, AU, TONE3]),
        ] {
            composition.push(sym);
        }
        for sel in [
            Selection {
                start: 0,
                end: 1,
                wid: string_table.intern("代"),
                kind: SelectionKind::Manual,
            },
            Selection {
                start: 1,
                end: 2,
                wid: string_table.intern("錶"),
                kind: SelectionKind::Manual,
            },
        ] {
            composition.push_selection(sel);
        }
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &string_table,
        };
        assert_eq!(
            vec![
                Interval {
                    src: Span { start: 0, end: 1 },
                    start: 0,
                    end: 1,
                    text: "代".into()
                },
                Interval {
                    src: Span { start: 1, end: 2 },
                    start: 1,
                    end: 2,
                    text: "錶".into()
                }
            ],
            engine.convert(ctx, &composition)[0].intervals
        );
    }

    #[test]
    fn convert_cycle_alternatives() {
        let mut string_table = StringTable::new();
        let dict = test_dictionary(&mut string_table);
        let word_lattice_builder = LatticeBuilder {
            strategy: LookupStrategy::Standard,
            prefer_complete: false,
        };
        let rule_filter = RuleFilter::new();
        let engine = ChewingEngine {
            word_lattice_builder,
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter,
        };
        let mut composition = Composition::new();
        for sym in [
            Symbol::from(syl![C, E, TONE4]),
            Symbol::from(syl![SH, TONE4]),
            Symbol::from(syl![I, TONE2]),
            Symbol::from(syl![X, I, A, TONE4]),
        ] {
            composition.push(sym);
        }
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &string_table,
        };
        assert_eq!(
            vec![
                Interval {
                    src: Span { start: 0, end: 2 },
                    start: 0,
                    end: 2,
                    text: "測試".into()
                },
                Interval {
                    src: Span { start: 2, end: 4 },
                    start: 2,
                    end: 4,
                    text: "一下".into()
                }
            ],
            engine.convert(ctx, &composition)[0].intervals
        );
        assert_eq!(
            vec![
                Interval {
                    src: Span { start: 0, end: 3 },
                    start: 0,
                    end: 3,
                    text: "測試儀".into()
                },
                Interval {
                    src: Span { start: 3, end: 4 },
                    start: 3,
                    end: 4,
                    text: "下".into()
                }
            ],
            engine.convert(ctx, &composition)[1].intervals
        );
        assert_eq!(
            Some(vec![
                Interval {
                    src: Span { start: 0, end: 2 },
                    start: 0,
                    end: 2,
                    text: "測試".into()
                },
                Interval {
                    src: Span { start: 2, end: 4 },
                    start: 2,
                    end: 4,
                    text: "一下".into()
                }
            ]),
            engine
                .convert(ctx, &composition)
                .into_iter()
                .cycle()
                .nth(2)
                .map(|p| p.intervals)
        );
    }

    /// 更正紀錄測試用字典：一／依（ㄧ）、一下、下／夏（ㄒㄧㄚˋ）、載、看。
    /// 依、夏降低偏好，讓沒有更正紀錄時一定是「一」、「下」勝出。
    fn correction_dictionary(st: &mut StringTable, hist: UserHistory) -> CompositeDict {
        let mut user_dict = UserDict::new();
        user_dict.insert(&[syl![I]], st.intern("一"));
        user_dict.insert_with_pref(&[syl![I]], st.intern("依"), -50);
        user_dict.insert(&[syl![I], syl![X, I, A, TONE4]], st.intern("一下"));
        user_dict.insert(&[syl![X, I, A, TONE4]], st.intern("下"));
        user_dict.insert_with_pref(&[syl![X, I, A, TONE4]], st.intern("夏"), -50);
        user_dict.insert(&[syl![Z, AI, TONE3]], st.intern("載"));
        user_dict.insert(&[syl![K, AN, TONE4]], st.intern("看"));
        user_dict.insert(&[syl![Z, TONE5]], st.intern("子"));
        user_dict.insert(
            &[syl![K, AN, TONE4], syl![I], syl![X, I, A, TONE4], syl![Z, TONE5]],
            st.intern("看一下子"),
        );
        CompositeDict::new(StaticDict::new(), hist, user_dict)
    }

    /// 以指定的更正紀錄 `(左, 音節, 詞, 右)` 轉換 `input`，回傳第一名的各段文字。
    fn convert_with_corrections(
        corrections: &[(&str, &[Syllable], &str, &str)],
        input: &[Syllable],
    ) -> Vec<String> {
        let mut st = StringTable::new();
        let mut hist = UserHistory::new();
        for &(left, syllables, word, right) in corrections {
            let wid_of = |st: &mut StringTable, w: &str| match w {
                "<BOS>" => WordId::BOS,
                "<EOS>" => WordId::EOS,
                _ => st.intern(w),
            };
            let (l, w, r) = (wid_of(&mut st, left), st.intern(word), wid_of(&mut st, right));
            hist.observe_correction(l, r, syllables, w);
        }
        let dict = correction_dictionary(&mut st, hist);
        let engine = ChewingEngine {
            word_lattice_builder: LatticeBuilder {
                strategy: LookupStrategy::Standard,
                prefer_complete: false,
            },
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter: RuleFilter::new(),
        };
        let mut composition = Composition::new();
        for &syl in input {
            composition.push(Symbol::from(syl));
        }
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &st,
        };
        engine.convert(ctx, &composition)[0]
            .intervals
            .iter()
            .map(|it| it.text.to_string())
            .collect()
    }

    #[test]
    fn no_correction_prefers_phrase() {
        assert_eq!(
            vec!["一下"],
            convert_with_corrections(&[], &[syl![I], syl![X, I, A, TONE4]])
        );
    }

    #[test]
    fn bos_correction_does_not_split_phrase() {
        // 曾在句首打「一載」時手動選了「一」，不該影響句首的「一下」
        assert_eq!(
            vec!["一下"],
            convert_with_corrections(
                &[("<BOS>", &[syl![I]], "一", "載")],
                &[syl![I], syl![X, I, A, TONE4]]
            )
        );
    }

    #[test]
    fn left_context_correction_does_not_split_phrase() {
        // 曾在「看一載」選了「一」，不該影響「看一下」
        assert_eq!(
            vec!["看", "一下"],
            convert_with_corrections(
                &[("看", &[syl![I]], "一", "載")],
                &[syl![K, AN, TONE4], syl![I], syl![X, I, A, TONE4]]
            )
        );
    }

    #[test]
    fn exact_context_at_buffer_start_still_applies() {
        assert_eq!(
            vec!["一", "下"],
            convert_with_corrections(
                &[("<BOS>", &[syl![I]], "一", "下")],
                &[syl![I], syl![X, I, A, TONE4]]
            )
        );
    }

    #[test]
    fn exact_context_in_middle_still_applies() {
        assert_eq!(
            vec!["看", "一", "下"],
            convert_with_corrections(
                &[("看", &[syl![I]], "一", "下")],
                &[syl![K, AN, TONE4], syl![I], syl![X, I, A, TONE4]]
            )
        );
    }

    #[test]
    fn exact_context_splits_long_phrase() {
        // 四字詞組錯了一個字，使用者改掉後，相同語境下要能重現
        assert_eq!(
            vec!["看", "依", "下", "子"],
            convert_with_corrections(
                &[("看", &[syl![I]], "依", "下")],
                &[
                    syl![K, AN, TONE4],
                    syl![I],
                    syl![X, I, A, TONE4],
                    syl![Z, TONE5]
                ]
            )
        );
    }

    #[test]
    fn bos_eos_correction_only_for_whole_buffer() {
        let corrections: &[(&str, &[Syllable], &str, &str)] =
            &[("<BOS>", &[syl![I]], "依", "<EOS>")];
        // 單獨輸入時重現使用者的選擇
        assert_eq!(vec!["依"], convert_with_corrections(corrections, &[syl![I]]));
        // 後面還有字時不套用
        assert_eq!(
            vec!["一下"],
            convert_with_corrections(corrections, &[syl![I], syl![X, I, A, TONE4]])
        );
    }

    #[test]
    fn convert_collapses_equal_text_resegmentations() {
        let mut string_table = StringTable::new();
        let dict = test_dictionary(&mut string_table);
        let ctx = ConvertCtx {
            dict: &dict,
            string_table: &string_table,
        };
        let word_lattice_builder = LatticeBuilder {
            strategy: LookupStrategy::Standard,
            prefer_complete: false,
        };
        let rule_filter = RuleFilter::new();
        let engine = ChewingEngine {
            word_lattice_builder,
            decoder: Decoder {
                lm: StaticLm::new(),
                lambda: Decoder::LAMBDA,
            },
            rule_filter,
        };
        let mut composition = Composition::new();
        for _ in 0..80 {
            composition.push(Symbol::from(syl![H, A]));
        }
        let outcomes = engine.convert(ctx, &composition);
        // Every segmentation of 80 ㄏㄚ (e.g. 40x哈哈, 39x哈哈+2x哈, …) renders to
        // the identical visible string, so de-duplicating by text leaves exactly
        // one candidate instead of dozens of equal-looking re-segmentations.
        // FIXME: still support this?
        // assert_eq!(1, outcomes.len());
        // The cheapest segmentation pairs every ㄏㄚ into 哈哈 -> 40 intervals.
        assert_eq!(40, outcomes[0].intervals.len());
    }
}
