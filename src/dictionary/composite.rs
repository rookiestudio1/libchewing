use crate::{
    conversion::{Candidate, Span},
    dictionary::{LookupStrategy, WordId, WordVariant},
    lm::StaticDict,
    user::{UserDict, UserHistory, corrections::CorrectionMarks},
    zhuyin::Syllable,
};

/// Combines the result from static, user, and runtime dictionary lookup.
#[derive(Debug)]
pub struct CompositeDict {
    pub(crate) static_dict: StaticDict,
    pub(crate) user_history: UserHistory,
    pub(crate) user_dict: UserDict,
}

/// 次要讀音的偏好值。
const SECONDARY_BOOST: i8 = -1;

/// Result from combined dictionary lookup.
#[derive(Debug, Clone, Default)]
pub struct CompositeEntry {
    /// Entry word.
    pub wid: WordId,
    /// Entry log10 probability from [UserHistory].
    pub hist_prob: f64,
    /// Corrections
    pub corr: CorrectionMarks,
    /// User preference from [UserDict].
    pub user_pref: Option<i8>,
}

// TODO: move this to Candidate
impl CompositeEntry {
    /// Combine the dictionary entry with a [Span] to form a [Candidate].
    pub(crate) fn to_candidate(&self, span: Span) -> Candidate {
        Candidate {
            wid: self.wid,
            hist_prob: self.hist_prob,
            corr: self.corr.clone(),
            user_pref: self.user_pref,
            src: span,
        }
    }
}

impl CompositeDict {
    /// Returns a new `CompositeDict`.
    pub fn new(
        static_dict: StaticDict,
        user_history: UserHistory,
        user_dict: UserDict,
    ) -> CompositeDict {
        CompositeDict {
            static_dict,
            user_history,
            user_dict,
        }
    }

    /// 每個音節都完整符合的詞，聲調可以省略。沒有常用的詞時回傳 `None`。
    ///
    /// 每個音節都只打一個符號時，無法分辨是縮寫還是完整的音節（例如 ㄕ ㄖ 可以是「生日」，
    /// ㄧ ㄕ 可以是「醫生」），也回傳 `None`。
    pub(crate) fn lookup_complete(&self, syllables: &[Syllable]) -> Option<Vec<CompositeEntry>> {
        let is_single_symbol = |syl: &Syllable| {
            let parts = [syl.has_initial(), syl.has_medial(), syl.has_rime()];
            !syl.has_tone() && parts.into_iter().filter(|it| *it).count() == 1
        };
        if syllables.iter().all(is_single_symbol) {
            return None;
        }
        let found = self.lookup(syllables, LookupStrategy::OmittedTone);
        // 罕用詞與使用者刪除過的詞不優先
        let is_common =
            |it: &CompositeEntry| it.user_pref.is_none_or(|pref| pref >= SECONDARY_BOOST);
        found.iter().any(is_common).then_some(found)
    }

    /// Looks up `syllables` from all dictionaries and returns the combined result.
    pub fn lookup(&self, syllables: &[Syllable], strategy: LookupStrategy) -> Vec<CompositeEntry> {
        const UNCOMMON_BOOST: i8 = UserDict::MIN + 1;
        const SUPPRESSION: i8 = UserDict::MIN / 2;
        // base value
        let mut res: Vec<_> = self
            .static_dict
            .lookup(syllables, strategy)
            .into_iter()
            .map(|ent| {
                let boost = match ent.variant {
                    WordVariant::Primary => None,
                    WordVariant::Secondary => Some(SECONDARY_BOOST),
                    WordVariant::Uncommon => Some(UNCOMMON_BOOST),
                };
                (ent.wid, f64::NEG_INFINITY, boost)
            })
            .collect();
        // history boost
        for (wid, hist_prob) in self.user_history.unigram(syllables, strategy) {
            if let Some(pos) = res.iter().position(|cand| cand.0 == wid) {
                res[pos].1 = hist_prob;
            } else {
                res.push((wid, hist_prob, None));
            }
        }
        // history suppression
        for wid in self.user_history.suppressed(syllables, strategy) {
            if let Some(pos) = res.iter().position(|cand| cand.0 == wid) {
                res[pos].2 = Some(SUPPRESSION);
            } else {
                res.push((wid, f64::NEG_INFINITY, Some(SUPPRESSION)));
            }
        }
        // user boost
        for (wid, user_pref) in self.user_dict.lookup(syllables, strategy) {
            if let Some(pos) = res.iter().position(|w| w.0 == wid) {
                res[pos].2 = Some(user_pref);
            } else {
                res.push((wid, f64::NEG_INFINITY, Some(user_pref)));
            }
        }
        let banned = self.user_dict.lookup_banned(syllables, strategy);
        let view = self.user_history.corrections_for(syllables);
        res.into_iter()
            .filter(|cand| !banned.contains(&cand.0))
            .map(|cand| CompositeEntry {
                wid: cand.0,
                hist_prob: cand.1,
                corr: view.marks(cand.0),
                user_pref: cand.2,
            })
            .collect()
    }
}
