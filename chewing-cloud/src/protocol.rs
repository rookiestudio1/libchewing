//! Google 輸入工具的請求與回應格式。

use chewing::conversion::remote::RemoteRequest;
use serde_json::Value;

use crate::FetchError;

/// 端點網址。
pub const ENDPOINT: &str = "https://inputtools.google.com/request";
/// 輸入法代碼。注音代碼不接受省略聲調的輸入，所以使用拼音代碼。
pub const INPUT_METHOD: &str = "zh-hant-t-i0-pinyin";

/// 組出 `text` 參數。前文要先自行編碼一次，再隨整個網址編碼一次。
pub(crate) fn build_text(req: &RemoteRequest) -> String {
    let pinyin = req.pinyin.join("'");
    if req.context.is_empty() {
        return pinyin;
    }
    // 前文只有中文字，全部位元組都需要編碼
    let context: String = req.context.bytes().map(|b| format!("%{b:02X}")).collect();
    format!("|{context},{pinyin}")
}

/// 取出涵蓋整段輸入的首選。沒有候選，或字數與音節數不同時回傳 `Ok(None)`。
pub(crate) fn parse_reply(body: &str, syllables: usize) -> Result<Option<String>, FetchError> {
    let reply: Value = serde_json::from_str(body).map_err(|_| FetchError::Protocol)?;
    if reply[0] != "SUCCESS" {
        return Err(FetchError::Protocol);
    }
    let candidates = reply[1][0][1].as_array().ok_or(FetchError::Protocol)?;
    Ok(candidates
        .first()
        .and_then(Value::as_str)
        .filter(|text| text.chars().count() == syllables)
        .map(String::from))
}

#[cfg(test)]
mod tests {
    use chewing::conversion::remote::RemoteRequest;

    use super::{build_text, parse_reply};
    use crate::FetchError;

    fn req(pinyin: &[&str], context: &str) -> RemoteRequest {
        RemoteRequest {
            pinyin: pinyin.iter().map(|p| p.to_string()).collect(),
            context: context.into(),
        }
    }

    #[test]
    fn text_without_context() {
        assert_eq!("jin'tian", build_text(&req(&["jin", "tian"], "")));
    }

    #[test]
    fn text_with_context_is_percent_encoded_once() {
        assert_eq!("|%E8%80%83,shi", build_text(&req(&["shi"], "考")));
    }

    #[test]
    fn parses_top_candidate() {
        let body = r#"["SUCCESS",[["jin'tian",["今天","今"],[],{"matched_length":[8,3]}]]]"#;
        assert_eq!(Some("今天".into()), parse_reply(body, 2).unwrap());
    }

    #[test]
    fn length_mismatch_and_empty_are_none() {
        let body = r#"["SUCCESS",[["ye'ti",["yeti"],[],{}]]]"#;
        assert_eq!(None, parse_reply(body, 2).unwrap());
        let body = r#"["SUCCESS",[["zzz",[],[],{"candidate_type":[]}]]]"#;
        assert_eq!(None, parse_reply(body, 1).unwrap());
    }

    #[test]
    fn garbage_is_protocol_error() {
        for body in [
            "<html>",
            r#"["INVALID_INPUT_METHOD_NAME"]"#,
            "[]",
            r#"["SUCCESS",[]]"#,
        ] {
            assert!(
                matches!(parse_reply(body, 1), Err(FetchError::Protocol)),
                "{body}"
            );
        }
    }
}
