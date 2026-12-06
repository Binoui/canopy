//! Navigation rules shared by the desktop and phone.

use std::time::Duration;

use url::Url;

use crate::address::{same_resource, web_url};

/// How long after a click or Enter a script route still counts as the person's step. Sites
/// like YouTube fetch the next page's data before they change the address.
pub const ROUTE_AFTER_PRESS: Duration = Duration::from_secs(4);

/// Recognizes a same-origin route to another resource within four seconds of a press.
/// The caller consumes the press on the first history entry, including fragment changes.
pub fn clicked_route(
    since_press: Duration,
    background: bool,
    page_url: &Url,
    entry_uri: &str,
) -> Option<Url> {
    if since_press > ROUTE_AFTER_PRESS || background {
        return None;
    }
    let url = web_url(entry_uri).ok()?;
    (url.origin() == page_url.origin() && !same_resource(&url, page_url)).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Url {
        Url::parse("https://m.youtube.com/").unwrap()
    }

    #[test]
    fn a_route_soon_after_a_press_is_a_step() {
        let route = clicked_route(
            ROUTE_AFTER_PRESS,
            false,
            &page(),
            "https://m.youtube.com/shorts/MGbjt4EfIQg",
        );
        assert_eq!(route.unwrap().path(), "/shorts/MGbjt4EfIQg");
    }

    #[test]
    fn late_background_fragment_and_foreign_routes_are_not_steps() {
        let late = ROUTE_AFTER_PRESS + Duration::from_millis(1);
        assert!(clicked_route(late, false, &page(), "https://m.youtube.com/a").is_none());
        let soon = Duration::from_millis(10);
        assert!(clicked_route(soon, true, &page(), "https://m.youtube.com/a").is_none());
        assert!(clicked_route(soon, false, &page(), "https://m.youtube.com/#top").is_none());
        assert!(clicked_route(soon, false, &page(), "https://example.org/a").is_none());
        assert!(clicked_route(soon, false, &page(), "about:blank").is_none());
    }
}
