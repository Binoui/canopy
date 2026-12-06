//! Web views a host app owns and the core drives.
//!
//! The Android app is the first host. Kotlin owns each `WebView`, forwards its callbacks
//! and the person's actions as [`Input`]s, and carries out the [`Update`] each one returns.
//! Every tree decision is made here, with the rules the desktop also uses
//! ([`policy::clicked_route`], [`policy::back_target`], [`policy::startup_choice`],
//! [`Waiting`], [`forest::resting_visit`], [`forest::site_icon`]), so the phone grows the
//! same trees.
//!
//! The pipeline rests on Android System WebView's callback order, measured on WebView 113
//! and 134:
//! - `onPageStarted` reports a cross-document commit at its final address. A load that then
//!   fails reports `onReceivedError` right after it, so a start alone is not a page.
//! - `doUpdateVisitedHistory` follows. It is the commit point of a started load, and the
//!   only signal of a same-document change.
//! - `shouldOverrideUrlLoading` never fires for `loadUrl` or a traversal; a redirect fires
//!   it with its redirect flag before the start.

use url::Url;

use crate::{
    address::web_url,
    browser::{TreeId, VisitId},
};

/// A web view the host owns. Keys are never reused, so a callback from a destroyed view
/// never reaches its successor.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ViewKey(pub u64);

/// A page as one view shows it. A long-press or a popup names the page it came from, so
/// an answer that arrives after the view moved on applies to that page or to nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentKey {
    pub view: ViewKey,
    pub page: VisitId,
}

/// A web view's back-forward list, oldest first, as `copyBackForwardList` reports it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineHistory {
    entries: Vec<Url>,
    index: usize,
}

impl EngineHistory {
    /// `None` unless `index` names one of `entries`.
    pub fn new(entries: Vec<Url>, index: usize) -> Option<Self> {
        (index < entries.len()).then_some(Self { entries, index })
    }

    pub fn entries(&self) -> &[Url] {
        &self.entries
    }

    pub fn index(&self) -> usize {
        self.index
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressScope {
    /// A child of the page on screen. With no page on screen, a new tree.
    ThisTree,
    NewTree,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkChoice {
    /// Queue the link under the page that offered it, without leaving that page.
    Later,
    /// Follow the link as a child of the page that offered it.
    Open,
    NewTree,
}

/// One thing that happened: an action of the person, or a callback of one web view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Input {
    /// The host is ready to show pages: at launch, and after it attached again.
    Resume,
    /// The host destroyed every web view. Nothing is shown until [`Input::Resume`].
    DetachHost,
    /// How many web views may stay alive, from the host's memory signals. At least 1.
    LiveLimit(usize),
    /// Typed text in the address bar: an address, or words to search for.
    Address {
        text: String,
        scope: AddressScope,
    },
    /// The bar's Next, naming the waiting page the bar showed.
    Next {
        expected: VisitId,
    },
    OpenPage(VisitId),
    /// An island: the tree opens on its resting page.
    OpenTree(TreeId),
    /// System Back on a page, with the shown view's list as the engine reports it now.
    /// `None` when the list is empty.
    Back {
        history: Option<EngineHistory>,
    },
    /// A long-press on a link in `from`.
    OfferLink {
        from: DocumentKey,
        url: Url,
        text: String,
    },
    ChooseLink {
        offer: u64,
        choice: LinkChoice,
    },
    /// Undo of Later: the waiting page and the waiting pages under it go away.
    UndoLater(VisitId),
    /// A callback of one web view, stamped with the host's monotonic clock when it fired.
    Observe {
        view: ViewKey,
        at_ms: u64,
        observation: Observation,
    },
    /// The host's answer to [`EngineEffect::Issue`], sent before it calls the engine, so
    /// every callback after it belongs to the issued load or a later one.
    Issued {
        view: ViewKey,
        issue: u64,
        accepted: bool,
    },
    /// A popup opened by a tap in `from` asked for `url`.
    PopupTarget {
        from: DocumentKey,
        url: Url,
    },
    /// The engine lost this view's renderer.
    ViewLost(ViewKey),
}

/// One main-frame callback, with the values the driver reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Observation {
    /// A tap in the page, not a scroll or a long-press, or the Enter key.
    Press,
    /// `shouldOverrideUrlLoading` for the main frame, after [`decide`] let it through.
    Requested { url: Url, redirect: bool },
    /// The main frame is about to send a POST request.
    FormPost,
    /// `onPageStarted`.
    Started { url: Url },
    /// `doUpdateVisitedHistory`, with the list as it is after the change.
    HistoryChanged { url: Url, history: EngineHistory },
    /// `onReceivedTitle`, with the view's address when it fired.
    Title { url: Url, title: String },
    /// `onPageFinished`.
    Finished { url: Url },
    /// `onReceivedError` for the main frame, or a certificate the host refused.
    Failed { url: Url },
    /// Where the page is scrolled, in CSS pixels, reported when the view is hidden.
    Scrolled { url: Url, y: i64 },
}

/// What the host does after an input, in order: engine effects, chrome effects, then the
/// frame when it changed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Update {
    pub engine: Vec<EngineEffect>,
    pub chrome: Vec<ChromeEffect>,
    pub frame: Option<Frame>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineEffect {
    /// Create this view's `WebView`, attached and invisible.
    Mount(ViewKey),
    /// Destroy this view's `WebView`. Its pages stay in the forest.
    Retire(ViewKey),
    /// Answer with [`Input::Issued`], then run the operation.
    Issue {
        view: ViewKey,
        id: u64,
        operation: Operation,
    },
    /// Make this view the visible one.
    Show(ViewKey),
    /// Scroll the page, in CSS pixels.
    ScrollTo { view: ViewKey, y: i64 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    LoadUrl(Url),
    /// Refuse unless the list still equals `expected`, then `goBackOrForward` to `index`.
    Traverse {
        expected: EngineHistory,
        index: usize,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChromeEffect {
    /// Open the long-press sheet, Later first.
    LinkSheet(LinkOffer),
    /// Later queued this page; the host can offer to undo it.
    Queued(VisitId),
    /// Later was refused: the page that offered the link changed or is loading another.
    LaterRefused,
    /// Back has nothing left in this tree: zoom out to all trees.
    ShowIslands,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkOffer {
    pub id: u64,
    pub url: Url,
    pub text: String,
}

/// What the screen shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    /// Moves whenever the forest changed. The host re-reads its maps when it moves.
    pub revision: u64,
    /// `None` on the start screen.
    pub showing: Option<Showing>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Showing {
    pub view: ViewKey,
    /// The page the view committed. `None` while a new view loads its first page.
    pub page: Option<PageBadge>,
    pub tree: Option<TreeBadge>,
    pub status: Status,
    /// The first waiting page of this tree, in the shared order.
    pub next: Option<NextUp>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    Ready,
    Loading(Url),
    /// The engine shows its error page for this address over the page.
    Failed(Url),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PageBadge {
    pub id: VisitId,
    pub name: String,
    pub url: Url,
    /// The key of the page's icon.
    pub site: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeBadge {
    pub id: TreeId,
    pub name: String,
    /// The key of the icon that stands for the tree.
    pub site: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NextUp {
    pub page: PageBadge,
    pub waiting: usize,
}

/// Why an input was not carried out. A stale input is not an error: it changes nothing.
#[derive(Debug)]
pub enum Error {
    /// The person's input cannot be used. The message is for the person.
    Input(String),
    /// The page or tree asked for is not in an open tree any more.
    Gone(String),
    /// The database failed. Nothing was half written.
    Store(anyhow::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(message) | Self::Gone(message) => f.write_str(message),
            Self::Store(error) => write!(f, "{error:#}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<anyhow::Error> for Error {
    fn from(error: anyhow::Error) -> Self {
        Self::Store(error)
    }
}

/// The answer to `shouldOverrideUrlLoading`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Proceed,
    /// Hand the address to another app.
    Outside,
    Refuse,
}

/// Decides a navigation from memory alone, so the host can answer on the main thread.
/// Subframes and web addresses go ahead; `mailto:`, `tel:`, `intent:` and other app
/// schemes go to other apps; the engine's own and local schemes are refused.
pub fn decide(url: &str, main_frame: bool) -> Decision {
    if !main_frame || web_url(url).is_ok() {
        return Decision::Proceed;
    }
    match Url::parse(url).as_ref().map(Url::scheme) {
        Ok(
            "http" | "https" | "about" | "blob" | "chrome" | "chrome-error" | "content" | "data"
            | "file" | "filesystem" | "javascript" | "view-source" | "ws" | "wss",
        )
        | Err(_) => Decision::Refuse,
        Ok(_) => Decision::Outside,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_lets_the_web_through_and_hands_app_schemes_out() {
        for (url, main_frame, decision) in [
            ("https://example.org/", true, Decision::Proceed),
            ("http://localhost:8080/", true, Decision::Proceed),
            ("mailto:someone@example.org", true, Decision::Outside),
            ("tel:+33100000000", true, Decision::Outside),
            (
                "intent://scan/#Intent;scheme=zxing;package=com.google.zxing.client.android;end",
                true,
                Decision::Outside,
            ),
            ("market://details?id=org.example", true, Decision::Outside),
            ("about:blank", true, Decision::Refuse),
            ("file:///sdcard/secret", true, Decision::Refuse),
            ("javascript:alert(1)", true, Decision::Refuse),
            ("chrome-error://chromewebdata/", true, Decision::Refuse),
            ("content://contacts/people", true, Decision::Refuse),
            ("https://", true, Decision::Refuse),
            ("not a url", true, Decision::Refuse),
            ("about:blank", false, Decision::Proceed),
        ] {
            assert_eq!(decide(url, main_frame), decision, "{url}");
        }
    }

    #[test]
    fn a_history_index_must_name_an_entry() {
        let url = Url::parse("https://example.org/").unwrap();
        assert!(EngineHistory::new(vec![url.clone()], 0).is_some());
        assert!(EngineHistory::new(vec![url], 1).is_none());
        assert!(EngineHistory::new(Vec::new(), 0).is_none());
    }
}
