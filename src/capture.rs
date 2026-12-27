use anyhow::{bail, Result};
use serde_json::Value;
use url::Url;

use crate::{
    address::web_url,
    browser::{CaptureKind, CapturePayload},
};

pub const MAX_CAPTURE_CHARS: usize = 200_000;

#[cfg(feature = "desktop")]
pub const DESKTOP_HELPER_JS: &str = concat!(
    "(() => {\n",
    include_str!("capture_core.js"),
    "\n",
    include_str!("capture_desktop.js"),
    "\n})();"
);

const ANDROID_PAGE_CAPTURE_JS: &str = concat!(
    "(() => {\n",
    include_str!("capture_core.js"),
    "\nreturn capture(false);\n})();"
);

const ANDROID_SELECTION_CAPTURE_JS: &str = concat!(
    "(() => {\n",
    include_str!("capture_core.js"),
    "\nreturn capture(true);\n})();"
);

pub fn android_capture_script(kind: CaptureKind) -> &'static str {
    match kind {
        CaptureKind::Page => ANDROID_PAGE_CAPTURE_JS,
        CaptureKind::Selection => ANDROID_SELECTION_CAPTURE_JS,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DomCapture {
    Blocked,
    Empty,
    Ready(Box<CapturePayload>),
}

pub fn parse_dom_capture(raw_json: &str, kind: CaptureKind) -> Result<DomCapture> {
    parse_dom_value(serde_json::from_str(raw_json)?, kind)
}

pub fn parse_dom_value(value: Value, kind: CaptureKind) -> Result<DomCapture> {
    if value.is_null() {
        return Ok(DomCapture::Empty);
    }
    if !value.is_object() {
        bail!("Capture result must be a JSON object.");
    }
    if value
        .get("blocked")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Ok(DomCapture::Blocked);
    }
    let document_url = web_url(&bounded_string(&value, "document_url", 8192))?;
    let text = bounded_string(&value, "text", MAX_CAPTURE_CHARS);
    if text.trim().is_empty() {
        return Ok(DomCapture::Empty);
    }
    Ok(DomCapture::Ready(Box::new(CapturePayload {
        citation_url: same_origin_citation(&value, "citation_url", &document_url),
        document_url,
        title: bounded_string(&value, "title", 1000),
        text,
        kind,
    })))
}

fn bounded_string(value: &Value, name: &str, limit: usize) -> String {
    value
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(limit)
        .collect()
}

fn same_origin_citation(value: &Value, name: &str, page: &Url) -> Option<Url> {
    value
        .get(name)
        .and_then(Value::as_str)
        .and_then(|raw| web_url(raw).ok())
        .filter(|url| url.origin() == page.origin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_scripts_have_no_webkit_handler_references() {
        for kind in [CaptureKind::Page, CaptureKind::Selection] {
            let script = android_capture_script(kind);
            assert!(!script.contains("messageHandlers"));
            assert!(!script.contains("webkit"));
            assert!(!script.contains("__canopyMemory"));
        }
        assert!(android_capture_script(CaptureKind::Page).contains("return capture(false);"));
        assert!(android_capture_script(CaptureKind::Selection).contains("return capture(true);"));
    }

    #[test]
    fn parse_dom_capture_handles_null_malformed_blocked_and_empty() {
        assert_eq!(
            parse_dom_capture("null", CaptureKind::Page).unwrap(),
            DomCapture::Empty
        );
        assert!(parse_dom_capture("{broken", CaptureKind::Page).is_err());
        assert!(parse_dom_capture("42", CaptureKind::Page).is_err());
        assert!(parse_dom_capture("\"text\"", CaptureKind::Selection).is_err());

        let blocked = r#"{"document_url":"https://example.org/login","title":"Sign in","text":"","citation_url":null,"blocked":true}"#;
        assert_eq!(
            parse_dom_capture(blocked, CaptureKind::Selection).unwrap(),
            DomCapture::Blocked
        );

        let empty = r#"{"document_url":"https://example.org/","title":"Empty","text":"  \n\t ","citation_url":null,"blocked":false}"#;
        assert_eq!(
            parse_dom_capture(empty, CaptureKind::Page).unwrap(),
            DomCapture::Empty
        );

        let non_web = r#"{"document_url":"about:blank","title":"","text":"hello","citation_url":null,"blocked":false}"#;
        assert!(parse_dom_capture(non_web, CaptureKind::Page).is_err());
    }

    #[test]
    fn parse_dom_capture_validates_citation_and_caps_unicode_chars() {
        let ready = r#"{"document_url":"https://example.org/post","title":"Article","text":"Hello world","citation_url":"https://example.org/post#c1","blocked":false}"#;
        let parsed = parse_dom_capture(ready, CaptureKind::Selection).unwrap();
        assert_eq!(
            parsed,
            DomCapture::Ready(Box::new(CapturePayload {
                document_url: Url::parse("https://example.org/post").unwrap(),
                citation_url: Some(Url::parse("https://example.org/post#c1").unwrap()),
                title: "Article".into(),
                text: "Hello world".into(),
                kind: CaptureKind::Selection,
            }))
        );

        let cross_origin = r#"{"document_url":"https://example.org/post","title":"Article","text":"Hello","citation_url":"https://evil.test/post#c1","blocked":false}"#;
        match parse_dom_capture(cross_origin, CaptureKind::Selection).unwrap() {
            DomCapture::Ready(payload) => assert_eq!(payload.citation_url, None),
            other => panic!("expected Ready, got {other:?}"),
        }

        let long_text: String = std::iter::repeat_n('é', MAX_CAPTURE_CHARS + 25).collect();
        let long_json = serde_json::json!({
            "document_url": "https://example.org/long",
            "title": "Long",
            "text": long_text,
            "citation_url": null,
            "blocked": false,
        })
        .to_string();
        match parse_dom_capture(&long_json, CaptureKind::Page).unwrap() {
            DomCapture::Ready(payload) => {
                assert_eq!(payload.text.chars().count(), MAX_CAPTURE_CHARS);
            }
            other => panic!("expected Ready, got {other:?}"),
        }
    }
}
