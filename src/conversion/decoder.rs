//! Decode WordLattice to ranked hypotheses

use std::{
    collections::{BTreeSet, BinaryHeap},
    iter,
};

use crate::{
    conversion::{
        Candidate, OrderedF64, Span,
        word_lattice::{Edge, Lattice},
    },
    dictionary::{CompositeEntry, WordId},
    lm::static_lm::StaticLm,
    user::UserHistory,
};

/// Converts word lattice to possible sentence hypotheses.
///
/// The current algorithm runs with complexity O(L·E·K) where *L* is
/// the length of the sentence, *E* is the number of words in the lattice,
/// *K* is the number of returned results.
#[derive(Clone, Debug)]
pub struct Decoder {
    /// Bigram and unigram language model.
    pub lm: StaticLm,
    /// Bigram to unigram back-off weight.
    ///
    /// [`Decoder::LAMBDA`] can be used as the default.
    ///
    /// Valid lambda should be between 0.1 and 0.9. Values outside of that
    /// range will ruin the decoding accuracy.
    pub lambda: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct DecoderCtx<'a> {
    pub hist: &'a UserHistory,
}

/// A possible sentence output.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Hypothesis {
    /// Candidate word or string in input order.
    pub candidates: Vec<Candidate>,
    /// Cost calculated from probabilities. Lower is better.
    pub cost: f64,
}

impl Decoder {
    /// Default bigram to unigram back-off weight
    pub const LAMBDA: f64 = 0.8;

    /// Decodes the word lattice and returns the n-best hypotheses.
    ///
    /// # Parameters
    ///
    /// - `lattice`: a word lattice
    /// - `n`: decode the n-best hypotheses
    ///
    /// # Returns
    ///
    /// A list of [`Hypothesis`] sorted from most likely to least likely.
    pub fn decoden(&self, ctx: DecoderCtx<'_>, mut lattice: Lattice, n: u8) -> Vec<Hypothesis> {
        if lattice.edges.is_empty() {
            return vec![Hypothesis::default()];
        }

        // Prune
        const KEEP_PER_SPAN: usize = 20;
        for es in lattice.edges.iter_mut() {
            if es.len() <= KEEP_PER_SPAN {
                continue;
            }
            let mut ranked: Vec<_> = es
                .iter()
                .map(|e| {
                    (
                        e.end,
                        OrderedF64(self.cost_fun(ctx, &Candidate::unknown(), &e.cand)),
                        e.clone(),
                    )
                })
                .collect();
            // group by span end, cheapest-first within each span
            ranked.sort_by_key(|&(end, cost, _)| (end, cost));

            es.clear();
            for group in ranked.chunk_by(|a, b| a.0 == b.0) {
                es.extend(group.iter().take(KEEP_PER_SPAN).map(|(_, _, e)| e.clone()));
            }
        }

        let paths = find_k_paths(n, &lattice, |w1, w2| self.cost_fun(ctx, w1, w2));
        paths
    }
    /// Rank the candidate list using the decoder's cost function.
    ///
    /// # Returns
    ///
    /// Candidates sorted from most likely to least likely.
    pub fn rank(
        &self,
        ctx: DecoderCtx<'_>,
        prevs: Vec<CompositeEntry>,
        nexts: Vec<CompositeEntry>,
        candidates: Vec<CompositeEntry>,
    ) -> Vec<CompositeEntry> {
        let unknown = CompositeEntry {
            wid: WordId::UNKNOWN,
            ..Default::default()
        };
        let span = Span::default();
        let mut ranked = Vec::with_capacity(prevs.len() * nexts.len() * candidates.len());
        for cand in &candidates {
            let cand_cand = &cand.to_candidate(span);
            for prev in prevs.iter().chain(iter::once(&unknown)) {
                let prev_cand = &prev.to_candidate(span);
                for next in nexts.iter().chain(iter::once(&unknown)) {
                    let next_cand = &next.to_candidate(span);
                    let cost = self.rank_cost(ctx, prev_cand, cand_cand)
                        + self.rank_cost(ctx, cand_cand, next_cand);
                    ranked.push((OrderedF64(cost), cand));
                }
            }
        }
        let mut seen = BTreeSet::new();
        ranked.sort_by_key(|(cost, _)| *cost);
        ranked
            .into_iter()
            .filter(|(_, w)| {
                if seen.contains(&w.wid) {
                    false
                } else {
                    seen.insert(w.wid);
                    true
                }
            })
            .map(|(_, w)| w.clone())
            .collect()
    }
    /// 斷詞搜尋用的成本。exact 更正加分跟路徑有關，改由 [`find_k_paths`] 計算。
    fn cost_fun(&self, ctx: DecoderCtx<'_>, w1: &Candidate, w2: &Candidate) -> f64 {
        let cost = self.lm_cost(ctx, w1, w2);
        cost - self.manual_boost(w2) - global_bonus(w2, cost)
    }
    /// 選字清單排序用的成本。
    ///
    /// 只決定同一段音節的候選順序、不影響斷詞，所以沿用寬鬆的比對：
    /// 左鄰或右鄰對上任何一筆更正紀錄就加分。
    fn rank_cost(&self, ctx: DecoderCtx<'_>, w1: &Candidate, w2: &Candidate) -> f64 {
        let cost = self.lm_cost(ctx, w1, w2);
        let bonus = if w2.corr.has_left(w1.wid) || w1.corr.has_right(w2.wid) {
            (EXACT_BONUS * word_len(w2)).max(cost)
        } else {
            global_bonus(w2, cost)
        };
        cost - self.manual_boost(w2) - bonus
    }
    /// 語言模型與使用者歷史內插後的成本（-log10 機率）。
    fn lm_cost(&self, ctx: DecoderCtx<'_>, w1: &Candidate, w2: &Candidate) -> f64 {
        let (wid1, wid2) = (w1.wid, w2.wid);
        let hist_prob = w2.hist_prob;
        // Linear interpolation base unigram and history unigram
        let p_uni = log10_sum_exp(
            LOG10_LAMBDA_BASE_UNIGRAM + self.lm.unigram(wid2),
            LOG10_LAMBDA_HIST_UNIGRAM + hist_prob,
        );
        let p_bi = log10_sum_exp(
            LOG10_LAMBDA_BASE_BIGRAM + self.lm.bigram(wid1, wid2),
            LOG10_LAMBDA_HIST_BIGRAM + ctx.hist.bigram(wid1, wid2),
        );
        // Linear interpolation unigram and bigram
        let bigram_weight = self.lambda.log10();
        let unigram_weight = (1.0 - self.lambda).log10();
        let mixed = log10_sum_exp(bigram_weight + p_bi, unigram_weight + p_uni);
        -mixed
    }
    /// 使用者字典偏好帶來的成本調整量。
    fn manual_boost(&self, w2: &Candidate) -> f64 {
        // If there is any user pref and >= 0, shift it by base, otherwise keep 0
        let raw_user_pref = match w2.user_pref {
            Some(raw) if raw >= 0 => raw + 20,
            Some(raw) => raw,
            None => 0,
        };
        let manual_gain = raw_user_pref as f64 / 100.0;
        MANUAL_BOOST_FACTOR * word_len(w2) * manual_gain
    }
}

/// 詞的音節數，加分依此放大，長詞才不會輸給多個短詞的加分總和。
#[inline]
fn word_len(word: &Candidate) -> f64 {
    word.src.len().max(1) as f64
}

#[inline]
fn global_bonus(w2: &Candidate, cost: f64) -> f64 {
    if w2.corr.global {
        (GLOBAL_BONUS * word_len(w2)).max(cost)
    } else {
        0.0
    }
}

/// 路徑上 `prev_prev → prev → next` 跟 `prev` 的某筆更正紀錄完全相同時的加分。
///
/// 左右鄰詞都要對上才算，避免單字更正在不同語境下切斷詞組。對上時，
/// 進入 `prev` 的邊（成本 `in_cost`）與離開 `prev` 的邊（成本 `out_cost`）
/// 都壓到 0 以下，維持舊版完全對上時的加分量。
#[inline]
fn exact_bonus(
    prev_prev: WordId,
    prev: &Candidate,
    next: WordId,
    in_cost: f64,
    out_cost: f64,
) -> f64 {
    if prev.corr.matches(prev_prev, next) {
        let bonus = EXACT_BONUS * word_len(prev);
        bonus.max(in_cost) + bonus.max(out_cost)
    } else {
        0.0
    }
}

/// 取得 trail `tid` 所在詞的前一個詞；`tid` 是句首本身時沒有前一個詞。
#[inline]
fn word_before(trails: &[(usize, &Edge)], tid: usize) -> Option<WordId> {
    if tid == 0 {
        return None;
    }
    trails.get(trails[tid].0).map(|(_, edge)| edge.cand.wid)
}

const MANUAL_BOOST_FACTOR: f64 = 5.0;
const LOG10_LAMBDA_HIST_UNIGRAM: f64 = -0.221849;
const LOG10_LAMBDA_BASE_UNIGRAM: f64 = -0.30103;
const LOG10_LAMBDA_HIST_BIGRAM: f64 = -0.221849;
const LOG10_LAMBDA_BASE_BIGRAM: f64 = -0.30103;
const EXACT_BONUS: f64 = 10.0;
const GLOBAL_BONUS: f64 = 5.0;

#[inline]
fn log10_sum_exp(a: f64, b: f64) -> f64 {
    let hi = a.max(b);
    let lo = a.min(b);
    hi + (1.0 + 10f64.powf(lo - hi)).log10()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct KEntry {
    cost: OrderedF64,
    tid: usize,
    /// 進入這個詞那條邊的成本，供 exact 更正加分使用。
    in_cost: OrderedF64,
}

/// k-best Viterbi over the state space `(position, last surface)`.
///
/// exact 更正加分取決於前一個詞，不只是狀態中的最後一個詞，所以逐個 entry
/// 計算。每個狀態只保留 `k` 個 entry，在這個加分下結果是近似最佳解。
///
/// R. Schwartz and Y. . -L. Chow, "The N-best algorithms: an efficient
/// and exact procedure for finding the N most likely sentence
/// hypotheses," International Conference on Acoustics, Speech, and
/// Signal Processing, Albuquerque, NM, USA, 1990, pp. 81-84 vol.1, doi:
/// 10.1109/ICASSP.1990.115542. keywords: {Natural languages;Acoustic
/// beams;Speech},
fn find_k_paths<F>(k: u8, lattice: &Lattice, cost_fn: F) -> Vec<Hypothesis>
where
    F: Fn(&Candidate, &Candidate) -> f64,
{
    let len = lattice.len;
    let keep = k as usize;

    let mut trails: Vec<(usize, &Edge)> = vec![];
    // layers[p]: up to k-best (cost, tid) prefixes ending at p with a surface.
    let mut layers: Vec<Vec<(Candidate, BinaryHeap<KEntry>)>> = vec![vec![]; len + 1];

    let beg = Edge::beginning();
    trails.push((0, &beg));
    layers[0].push((
        Candidate::beginning(),
        BinaryHeap::from([KEntry {
            cost: OrderedF64(0.0),
            tid: 0,
            in_cost: OrderedF64(0.0),
        }]),
    ));

    for p in 0..len {
        let layer = std::mem::take(&mut layers[p]);
        for (prev, entries) in layer {
            for e in &lattice.edges[p] {
                let cost = cost_fn(&prev, &e.cand);
                let keep_list = get_keep_list(&mut layers[e.end as usize], &e.cand);
                for ent in &entries {
                    let bonus = word_before(&trails, ent.tid).map_or(0.0, |pp| {
                        exact_bonus(pp, &prev, e.cand.wid, ent.in_cost.0, cost)
                    });
                    insert_keep_k(
                        keep_list,
                        OrderedF64(ent.cost.0 + cost - bonus),
                        OrderedF64(cost),
                        ent.tid,
                        e,
                        &mut trails,
                        keep,
                    );
                }
            }
        }
    }

    let end = Candidate::end();
    let mut finals: Vec<KEntry> = layers[len]
        .iter()
        .flat_map(|(last, es)| {
            // Close the path with EOS.
            // NB: Only do this if the lattice is one word long. User
            // has reported that for longer sentence it produces unexpected selection.
            let end_cost = if len < 2 && last.wid != WordId::BOS {
                cost_fn(last, &end)
            } else {
                0.0
            };
            let trails = &trails;
            es.iter().map(move |ent| {
                // 句尾的右鄰詞是 <EOS>；沒有計算離開的邊時，離開成本以 0 計
                let bonus = word_before(trails, ent.tid).map_or(0.0, |pp| {
                    exact_bonus(pp, last, WordId::EOS, ent.in_cost.0, end_cost)
                });
                KEntry {
                    cost: OrderedF64(ent.cost.0 + end_cost - bonus),
                    ..*ent
                }
            })
        })
        .collect();
    finals.sort_by_key(|e| e.cost);
    finals
        .into_iter()
        .take(keep)
        .map(|e| Hypothesis {
            candidates: reconstruct(&trails, e.tid),
            cost: e.cost.0,
        })
        .collect()
}

fn get_keep_list<'a>(
    layer: &'a mut Vec<(Candidate, BinaryHeap<KEntry>)>,
    surface: &Candidate,
) -> &'a mut BinaryHeap<KEntry> {
    if let Some(i) = layer.iter().position(|(s, _)| s.wid == surface.wid) {
        &mut layer[i].1
    } else {
        layer.push((surface.clone(), BinaryHeap::new()));
        let last = layer.len() - 1;
        &mut layer[last].1
    }
}

fn insert_keep_k<'e>(
    keep_list: &mut BinaryHeap<KEntry>,
    cost: OrderedF64,
    in_cost: OrderedF64,
    parent_tid: usize,
    e: &'e Edge,
    trails: &mut Vec<(usize, &'e Edge)>,
    keep: usize,
) {
    if keep == 0 {
        return;
    }
    if keep_list.len() == keep && keep_list.peek().is_some_and(|k| k.cost <= cost) {
        return;
    }
    let tid = trails.len();
    trails.push((parent_tid, e));
    keep_list.push(KEntry { cost, tid, in_cost });
    while keep_list.len() > keep {
        keep_list.pop();
    }
}

fn reconstruct(trails: &[(usize, &Edge)], tid: usize) -> Vec<Candidate> {
    let mut index = tid;
    let mut acc = Vec::with_capacity(64);
    while let Some((tid, edge)) = trails.get(index) {
        acc.push(edge.cand.clone());
        index = *tid;
        if index == 0 {
            break;
        }
    }
    acc.reverse();
    acc
}

#[cfg(test)]
mod test {
    use crate::{
        conversion::{
            Candidate, Hypothesis, Lattice, Span, decoder::find_k_paths, word_lattice::Edge,
        },
        dictionary::WordId,
        user::corrections::CorrectionMarks,
    };

    fn word(wid: u32) -> Candidate {
        Candidate {
            wid: WordId(wid),
            hist_prob: 0.0,
            corr: CorrectionMarks::default(),
            user_pref: None,
            src: Span::default(),
        }
    }

    #[test]
    fn rank_keeps_left_context_preference() {
        use crate::{
            conversion::{Decoder, DecoderCtx},
            dictionary::CompositeEntry,
            lm::StaticLm,
            user::UserHistory,
        };
        use std::collections::BTreeSet;

        let (kan, yi, yi2, zai) = (WordId(1), WordId(2), WordId(3), WordId(4));
        let entry = |wid, corr| CompositeEntry {
            wid,
            hist_prob: f64::NEG_INFINITY,
            corr,
            user_pref: None,
        };
        let marked = CorrectionMarks {
            contexts: BTreeSet::from([(kan, zai)]),
            global: false,
        };
        let decoder = Decoder {
            lm: StaticLm::new(),
            lambda: Decoder::LAMBDA,
        };
        let hist = UserHistory::new();
        // 前一個詞是「看」時，曾在「看」後面被選過的字要排第一
        let ranked = decoder.rank(
            DecoderCtx { hist: &hist },
            vec![entry(kan, CorrectionMarks::default())],
            vec![],
            vec![
                entry(yi, CorrectionMarks::default()),
                entry(yi2, marked),
            ],
        );
        assert_eq!(yi2, ranked[0].wid);
    }

    #[test]
    fn rank_keeps_right_context_preference() {
        use crate::{
            conversion::{Decoder, DecoderCtx},
            dictionary::CompositeEntry,
            lm::StaticLm,
            user::UserHistory,
        };
        use std::collections::BTreeSet;

        let (kan, yi, xia, xia2) = (WordId(1), WordId(2), WordId(3), WordId(4));
        let entry = |wid, corr| CompositeEntry {
            wid,
            hist_prob: f64::NEG_INFINITY,
            corr,
            user_pref: None,
        };
        // 前一段的「一」曾在 (看, 一, 夏) 語境被選過
        let prev_marked = CorrectionMarks {
            contexts: BTreeSet::from([(kan, xia2)]),
            global: false,
        };
        let decoder = Decoder {
            lm: StaticLm::new(),
            lambda: Decoder::LAMBDA,
        };
        let hist = UserHistory::new();
        let ranked = decoder.rank(
            DecoderCtx { hist: &hist },
            vec![entry(yi, prev_marked)],
            vec![],
            vec![
                entry(xia, CorrectionMarks::default()),
                entry(xia2, CorrectionMarks::default()),
            ],
        );
        // 前一個詞的右鄰紀錄是「夏」，選字清單要把它排第一
        assert_eq!(xia2, ranked[0].wid);
    }

    fn simple_cost(_c1: &Candidate, c2: &Candidate) -> f64 {
        if c2.wid == WordId::BOS || c2.wid == WordId::EOS {
            0.0
        } else {
            1.0
        }
    }

    #[test]
    fn simple_shortest_path() {
        let lattice = Lattice {
            len: 2,
            edges: vec![
                vec![
                    Edge {
                        end: 1,
                        cand: word(1),
                    },
                    Edge {
                        end: 2,
                        cand: word(3),
                    },
                ],
                vec![Edge {
                    end: 2,
                    cand: word(2),
                }],
            ],
        };

        assert_eq!(
            vec![Hypothesis {
                candidates: vec![word(3),],
                cost: 1.0
            }],
            find_k_paths(1, &lattice, simple_cost)
        );
    }

    fn multiple_cost(_c1: &Candidate, c2: &Candidate) -> f64 {
        if c2.wid == WordId::BOS || c2.wid == WordId::EOS {
            0.0
        } else {
            c2.wid.0 as f64
        }
    }

    #[test]
    fn multi_edge_shortest_path() {
        let lattice = Lattice {
            len: 2,
            edges: vec![
                vec![
                    Edge {
                        end: 1,
                        cand: word(1),
                    },
                    Edge {
                        end: 1,
                        cand: word(4),
                    },
                    Edge {
                        end: 2,
                        cand: word(5),
                    },
                ],
                vec![Edge {
                    end: 2,
                    cand: word(2),
                }],
            ],
        };

        assert_eq!(
            vec![Hypothesis {
                candidates: vec![word(1), word(2),],
                cost: 3.0
            }],
            find_k_paths(1, &lattice, multiple_cost)
        );
    }

    #[test]
    fn decode_empty_lattice() {
        let lattice = Lattice {
            len: 0,
            edges: vec![],
        };

        assert_eq!(
            vec![Hypothesis {
                candidates: vec![Candidate {
                    wid: WordId::BOS,
                    ..Default::default()
                },],
                cost: 0.0
            }],
            find_k_paths(1, &lattice, |_, _| 1.0)
        );
    }
}
