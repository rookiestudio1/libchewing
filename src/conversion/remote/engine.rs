//! 以遠端結果為主、本機結果為輔的轉換引擎。

use std::{cell::RefCell, rc::Rc};

use super::{RemoteStore, merge};
use crate::conversion::{ChewingEngine, Composition, ConversionEngine, ConvertCtx, Outcome};

/// 由遠端決定整句用字的引擎。
///
/// 只讀取 [`RemoteStore`] 中已經套用的結果，不會等待遠端。
#[derive(Debug)]
pub(crate) struct GoogleEngine {
    local: ChewingEngine,
    store: Rc<RemoteStore>,
    /// 編輯器每次按鍵會轉換好幾次，內容沒變時沿用上一次的結果。
    last: RefCell<Option<Conversion>>,
}

#[derive(Debug)]
struct Conversion {
    comp: Composition,
    generation: u64,
    outcomes: Vec<Outcome>,
}

impl GoogleEngine {
    pub(crate) fn new(local: ChewingEngine, store: Rc<RemoteStore>) -> GoogleEngine {
        GoogleEngine {
            local,
            store,
            last: RefCell::new(None),
        }
    }
}

impl ConversionEngine for GoogleEngine {
    fn convert<'a>(&'a self, ctx: ConvertCtx<'a>, comp: &'a Composition) -> Vec<Outcome> {
        let generation = self.store.generation();
        if let Some(last) = self.last.borrow().as_ref()
            && last.generation == generation
            && is_same(&last.comp, comp)
        {
            return last.outcomes.clone();
        }
        let outcomes = merge(
            self.local.convert(ctx, comp),
            ctx,
            comp,
            self.store.prefer_user(),
            &|req| self.store.lookup(req),
        );
        self.last.replace(Some(Conversion {
            comp: comp.clone(),
            generation,
            outcomes: outcomes.clone(),
        }));
        outcomes
    }
}

fn is_same(a: &Composition, b: &Composition) -> bool {
    a.symbols() == b.symbols() && a.gaps() == b.gaps() && a.selections() == b.selections()
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::GoogleEngine;
    use crate::{
        conversion::{
            ConversionEngine, ConvertCtx, Outcome,
            remote::{
                RemoteStore,
                testing::{composition, fuzzy_engine, request, syllables, words},
            },
        },
        dictionary::{CompositeDict, StringTable},
        user::{UserDict, UserHistory},
    };

    const NAME: &[(&str, &str)] = &[
        ("王", "ㄨㄤˊ"),
        ("小", "ㄒㄧㄠˇ"),
        ("曉", "ㄒㄧㄠˇ"),
        ("明", "ㄇㄧㄥˊ"),
        ("小明", "ㄒㄧㄠˇ ㄇㄧㄥˊ"),
    ];

    fn dict() -> (StringTable, CompositeDict) {
        let (st, static_dict) = words(NAME);
        let dict = CompositeDict::new(static_dict, UserHistory::new(), UserDict::new());
        (st, dict)
    }

    fn convert(
        engine: &dyn ConversionEngine,
        st: &StringTable,
        dict: &CompositeDict,
        input: &str,
    ) -> Vec<Outcome> {
        let ctx = ConvertCtx {
            dict,
            string_table: st,
        };
        engine.convert(ctx, &composition(input))
    }

    fn top(outcomes: &[Outcome]) -> String {
        outcomes[0].intervals.iter().map(|it| &*it.text).collect()
    }

    #[test]
    fn without_remote_results_equals_fuzzy_engine() {
        let (st, dict) = dict();
        let engine = GoogleEngine::new(fuzzy_engine(), Rc::new(RemoteStore::new()));
        for input in ["", "ㄨㄤ", "ㄨㄤ ㄒㄧㄠ ㄇㄧㄥ", "ㄨㄤ ㄒㄧㄠˇ ㄇㄧㄥ ㄨㄤ"]
        {
            assert_eq!(
                convert(&fuzzy_engine(), &st, &dict, input),
                convert(&engine, &st, &dict, input),
                "{input}"
            );
        }
    }

    #[test]
    fn uses_stored_results() {
        let (st, dict) = dict();
        let store = Rc::new(RemoteStore::new());
        let engine = GoogleEngine::new(fuzzy_engine(), store.clone());
        let input = "ㄨㄤ ㄒㄧㄠ ㄇㄧㄥ";
        for name in ["王曉明", "王小明"] {
            store.seed(request("wang xiao ming", ""), name.into());
            assert_eq!(name, top(&convert(&engine, &st, &dict, input)));
        }
    }

    #[test]
    fn result_is_reused_until_invalidated() {
        let (mut st, mut dict) = dict();
        let store = Rc::new(RemoteStore::new());
        let engine = GoogleEngine::new(fuzzy_engine(), store.clone());
        store.seed(request("wang xiao ming", ""), "王小明".into());
        let input = "ㄨㄤ ㄒㄧㄠ ㄇㄧㄥ";
        assert_eq!("王小明", top(&convert(&engine, &st, &dict, input)));

        let phrase = st.intern("王曉明");
        dict.user_dict
            .insert(&syllables("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ"), phrase);
        assert_eq!("王小明", top(&convert(&engine, &st, &dict, input)));
        store.invalidate();
        assert_eq!("王曉明", top(&convert(&engine, &st, &dict, input)));
        store.set_flags(false, false);
        assert_eq!("王小明", top(&convert(&engine, &st, &dict, input)));
    }

    #[test]
    fn different_input_is_converted_again() {
        let (st, dict) = dict();
        let engine = GoogleEngine::new(fuzzy_engine(), Rc::new(RemoteStore::new()));
        assert_eq!("王", top(&convert(&engine, &st, &dict, "ㄨㄤ")));
        assert_eq!("明", top(&convert(&engine, &st, &dict, "ㄇㄧㄥ")));
    }
}
