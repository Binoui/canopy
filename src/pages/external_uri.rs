use gtk::prelude::*;

const REFUSED_SCHEMES: &[&str] = &[
    "javascript",
    "data",
    "blob",
    "about",
    "file",
    "view-source",
    "filesystem",
    "ws",
    "wss",
    "chrome",
    "webkit",
    "canopy",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExternalUriDecision {
    Web,
    External { scheme: String },
    Refused,
}

pub fn classify_non_web_uri(uri: &str) -> ExternalUriDecision {
    if uri.is_empty() || uri.chars().any(char::is_control) {
        return ExternalUriDecision::Refused;
    }
    let Some((raw_scheme, _)) = uri.split_once(':') else {
        return ExternalUriDecision::Refused;
    };
    if !is_valid_scheme(raw_scheme) {
        return ExternalUriDecision::Refused;
    }
    let scheme = raw_scheme.to_ascii_lowercase();
    if matches!(scheme.as_str(), "http" | "https") {
        return ExternalUriDecision::Web;
    }
    if REFUSED_SCHEMES.contains(&scheme.as_str()) {
        return ExternalUriDecision::Refused;
    }
    ExternalUriDecision::External { scheme }
}

fn is_valid_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

pub(crate) fn launch_error_message(scheme: &str, error: &glib::Error) -> String {
    if error.matches(gio::IOErrorEnum::NotSupported) {
        format!("No app is installed to open {scheme}: links.")
    } else {
        format!("Could not open {scheme}: link. {}", error.message())
    }
}

pub(crate) fn launch_external_uri(
    widget: &gtk::Widget,
    uri: &str,
    scheme: String,
    on_error: impl FnOnce(String) + 'static,
) {
    let context = widget.display().app_launch_context();
    gio::AppInfo::launch_default_for_uri_async(
        uri,
        context.as_ref(),
        None::<&gio::Cancellable>,
        move |result| {
            if let Err(error) = result {
                on_error(launch_error_message(&scheme, &error));
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_application_schemes_are_classified_and_lowercased() {
        let cases = [
            ("mailto:hello@example.com", "mailto"),
            ("mailto:", "mailto"),
            ("MAILTO:Hello@Example.com?subject=Hi", "mailto"),
            ("tel:+15551234567", "tel"),
            ("magnet:?xt=urn:btih:0123456789abcdef", "magnet"),
            ("slack://channel?team=T123&id=C456", "slack"),
            ("zoommtg://zoom.us/join?confno=12345", "zoommtg"),
            ("vscode://file/tmp/example.rs:10:1", "vscode"),
            ("obsidian://open?vault=notes&file=home", "obsidian"),
            ("spotify:track:4cOdK2wGLETKBW3PvgPWqT", "spotify"),
            ("My-App+1.0://open/item", "my-app+1.0"),
        ];
        for (uri, expected) in cases {
            assert_eq!(
                classify_non_web_uri(uri),
                ExternalUriDecision::External {
                    scheme: expected.into()
                },
                "{uri}"
            );
        }
    }

    #[test]
    fn web_schemes_are_classified_as_web() {
        for uri in [
            "http://example.com",
            "https://example.com/path",
            "HTTP://EXAMPLE.COM",
            "Https://example.com",
            "http://",
            "https:",
        ] {
            assert_eq!(classify_non_web_uri(uri), ExternalUriDecision::Web, "{uri}");
        }
    }

    #[test]
    fn dangerous_and_internal_schemes_are_refused() {
        for uri in [
            "javascript:alert(1)",
            "JavaScript:void(0)",
            "data:text/html,<script>alert(1)</script>",
            "DATA:text/plain,hi",
            "blob:https://example.com/1234",
            "about:blank",
            "about:srcdoc",
            "file:///etc/passwd",
            "FILE:///tmp/a",
            "view-source:https://example.com",
            "filesystem:https://example.com/temporary/a.txt",
            "ws://example.com/socket",
            "wss://example.com/socket",
            "chrome://settings",
            "webkit://gpu",
            "canopy://open",
        ] {
            assert_eq!(
                classify_non_web_uri(uri),
                ExternalUriDecision::Refused,
                "{uri}"
            );
        }
    }

    #[test]
    fn malformed_schemes_and_control_characters_are_refused() {
        for uri in [
            "",
            "no-colon",
            ":missing-scheme",
            "1app://open",
            "+app://open",
            "-app://open",
            ".app://open",
            "bad_scheme://open",
            "bad scheme://open",
            " mailto:a@example.com",
            "mailto:a@example.com\n",
            "mailto:a@example.com\r\nbcc:evil@example.com",
            "vscode://file/tmp/a\0b",
            "tel:+123\t456",
            "mailto:a@example.com\x7f",
            "mailto:a@example.com\u{0085}",
        ] {
            assert_eq!(
                classify_non_web_uri(uri),
                ExternalUriDecision::Refused,
                "{uri}"
            );
        }
    }

    #[test]
    fn launch_error_message_distinguishes_missing_handler() {
        let missing = glib::Error::new(gio::IOErrorEnum::NotSupported, "no handler");
        assert_eq!(
            launch_error_message("mailto", &missing),
            "No app is installed to open mailto: links."
        );
        let failed = glib::Error::new(gio::IOErrorEnum::Failed, "exec failed");
        assert_eq!(
            launch_error_message("vscode", &failed),
            "Could not open vscode: link. exec failed"
        );
    }
}
