pub(in crate::app) mod transport;

use crate::app::Shell;
use ashpd::WindowIdentifier;
use async_channel::{Receiver, Sender};
use canopy_desktop::page::AuthOwner;
use futures_lite::{FutureExt, StreamExt};
use gpui::{AnyWindowHandle, AsyncApp, Context, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{collections::BTreeMap, collections::HashMap, fs::File, future::Future, time::Duration};
use zbus::{
    Connection, Proxy,
    connection::Builder,
    zvariant::{DynamicType, Fd, OwnedObjectPath, OwnedValue, Value},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const TITLE: &str = "Canopy page";
const DPI: f64 = 300.;
const PATIENCE: Duration = Duration::from_secs(300);
const UNCONFIRMED: &str = "Print not confirmed. Check the printer first.";

type Properties = HashMap<String, OwnedValue>;
type Failure<T> = Result<T, String>;

struct Print {
    document: u32,
    approved: bool,
    file: Sender<File>,
}

#[derive(Default)]
pub(crate) struct Prints(BTreeMap<u32, Print>);

impl Prints {
    fn open(&mut self, document: u32, id: u32) -> Option<Receiver<File>> {
        if self.0.contains_key(&id) || self.0.values().any(|print| !print.approved) {
            return None;
        }
        let (file, files) = async_channel::bounded(1);
        self.0.insert(
            id,
            Print {
                document,
                approved: false,
                file,
            },
        );
        Some(files)
    }

    fn approve(&mut self, id: u32) -> Option<u32> {
        let print = self.0.get_mut(&id).filter(|print| !print.approved)?;
        print.approved = true;
        Some(print.document)
    }

    fn take_approved(&mut self, id: u32) -> Option<Print> {
        self.0
            .get(&id)
            .is_some_and(|print| print.approved)
            .then(|| self.0.remove(&id))?
    }

    fn end(&mut self, id: u32) -> Option<Print> {
        self.0.remove(&id)
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(Debug, PartialEq, serde::Serialize)]
struct Layout {
    paper: [i32; 2],
    area: [i32; 4],
    landscape: bool,
    pages: Vec<[i32; 2]>,
    selection: bool,
}

fn fields(results: &mut Properties, name: &str) -> Option<Properties> {
    Properties::try_from(results.remove(name)?).ok()
}

fn text<'a>(fields: &'a Properties, name: &str) -> Option<&'a str> {
    fields.get(name)?.downcast_ref::<&str>().ok()
}

fn page_ranges(input: &str) -> Option<Vec<[i32; 2]>> {
    let mut ranges = input
        .split(',')
        .map(|part| {
            let (from, to) = part.split_once('-').unwrap_or((part, part));
            let range = [from.trim().parse().ok()?, to.trim().parse().ok()?];
            (range[0] >= 0 && range[0] <= range[1]).then_some(range)
        })
        .collect::<Option<Vec<[i32; 2]>>>()?;
    ranges.sort_unstable();
    ranges.dedup_by(|next, last| {
        let joined = next[0] <= last[1].saturating_add(1);
        if joined {
            last[1] = last[1].max(next[1]);
        }
        joined
    });
    Some(ranges)
}

impl Layout {
    fn new(settings: &Properties, page: &Properties) -> Option<Self> {
        let length = |name: &str| {
            let mm = page.get(name)?.downcast_ref::<f64>().ok()?;
            let dots = (mm / 25.4 * DPI).round();
            (0. ..=200. * DPI).contains(&dots).then_some(dots as i32)
        };
        let landscape = text(page, "Orientation").is_some_and(|name| name.contains("landscape"));
        let mut paper = [length("Width")?, length("Height")?];
        if landscape {
            paper.reverse();
        }
        let [left, top, right, bottom] =
            ["MarginLeft", "MarginTop", "MarginRight", "MarginBottom"].map(length);
        let (left, top) = (left?, top?);
        let area = [
            left,
            top,
            paper[0] - left - right?,
            paper[1] - top - bottom?,
        ];
        if area[2] <= 0 || area[3] <= 0 {
            return None;
        }
        let (pages, selection) = match text(settings, "print-pages").unwrap_or("all") {
            "all" => (Vec::new(), false),
            "selection" => (Vec::new(), true),
            "ranges" => (page_ranges(text(settings, "page-ranges")?)?, false),
            _ => return None,
        };
        Some(Self {
            paper,
            area,
            landscape,
            pages,
            selection,
        })
    }
}

async fn ask<B: serde::Serialize + DynamicType>(
    portal: &Proxy<'_>,
    method: &str,
    token: &str,
    body: &B,
    cancelled: impl Future<Output = ()>,
) -> zbus::Result<Option<(u32, Properties)>> {
    let bus = portal.connection();
    let sender = bus
        .unique_name()
        .ok_or_else(|| zbus::Error::Failure("No session bus name".into()))?
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("{PATH}/request/{sender}/{token}");
    let request = Proxy::new(bus, PORTAL, path.as_str(), "org.freedesktop.portal.Request").await?;
    let mut responses = request.receive_signal("Response").await?;
    let mut owners = portal.receive_owner_changed().await?;
    let answer = async {
        let started: OwnedObjectPath = portal.call(method, body).await?;
        if started.as_str() != path {
            return Err(zbus::Error::Failure("Unexpected print request".into()));
        }
        let response = responses
            .next()
            .await
            .ok_or_else(|| zbus::Error::Failure("No portal response".into()))?;
        response.body().deserialize().map(Some)
    };
    let lost = async {
        owners.next().await;
        Err(zbus::Error::Failure("The print service stopped".into()))
    };
    let cancelled = async {
        cancelled.await;
        Ok(None)
    };
    let result = cancelled.or(answer).or(lost).await;
    if !matches!(result, Ok(Some(_))) {
        let _ = request.call_noreply("Close", &()).await;
    }
    result
}

async fn submit(portal: &Proxy<'_>, parent: &str, token: u32, file: File) -> Failure<()> {
    let options = HashMap::from([
        ("handle_token", Value::from("print")),
        ("modal", Value::from(true)),
        ("token", Value::from(token)),
    ]);
    let timeout = async {
        async_io::Timer::after(PATIENCE).await;
    };
    let body = (parent, TITLE, Fd::from(&file), options);
    match ask(portal, "Print", "print", &body, timeout).await {
        Ok(Some((0 | 1, _))) => Ok(()),
        _ => Err(UNCONFIRMED.into()),
    }
}

async fn session() -> zbus::Result<(Connection, Proxy<'static>)> {
    let bus = Builder::session()?
        .method_timeout(Duration::from_secs(10))
        .build()
        .await?;
    let portal = Proxy::new(&bus, PORTAL, PATH, "org.freedesktop.portal.Print").await?;
    portal.get_property::<u32>("version").await?;
    Ok((bus, portal))
}

async fn run(
    parent: &str,
    selection: bool,
    files: Receiver<File>,
    approve: impl FnOnce(Layout) -> bool,
) -> Failure<()> {
    let unavailable = |error| format!("Printing is not available. {error}");
    let (_bus, portal) = session().await.map_err(unavailable)?;
    if files.is_closed() {
        return Ok(());
    }
    let options = HashMap::from([
        ("handle_token", Value::from("prepare")),
        ("modal", Value::from(true)),
        ("supported_output_file_formats", Value::from(vec!["pdf"])),
        ("has_current_page", Value::from(false)),
        ("has_selected_pages", Value::from(selection)),
    ]);
    let empty = HashMap::<&str, Value>::new;
    let body = (parent, TITLE, empty(), empty(), options);
    let ended = async {
        let _ = files.recv().await;
    };
    let mut results = match ask(&portal, "PreparePrint", "prepare", &body, ended).await {
        Ok(Some((0, results))) => results,
        Ok(Some((1, _)) | None) => return Ok(()),
        Ok(Some(_)) => return Err("The print dialog failed.".into()),
        Err(error) => return Err(unavailable(error)),
    };
    let token = results.get("token").and_then(|v| u32::try_from(v).ok());
    let settings = fields(&mut results, "settings");
    let page = fields(&mut results, "page-setup");
    let (Some(token), Some(settings), Some(page)) = (token, settings, page) else {
        return Err("The print dialog failed.".into());
    };
    let layout = Layout::new(&settings, &page).ok_or("These print settings are not supported.")?;
    if !approve(layout) {
        return Ok(());
    }
    let file = async { files.recv().await.ok().map(Some) };
    let timeout = async {
        async_io::Timer::after(PATIENCE).await;
        Some(None)
    };
    match file.or(timeout).await {
        Some(Some(file)) => submit(&portal, parent, token, file).await,
        Some(None) => Err("The page took too long to print.".into()),
        None => Ok(()),
    }
}

fn handles(window: &Window) -> Option<(RawWindowHandle, RawDisplayHandle)> {
    let surface = HasWindowHandle::window_handle(window).ok()?.as_raw();
    let display = HasDisplayHandle::display_handle(window).ok()?.as_raw();
    Some((surface, display))
}

async fn identify(window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<WindowIdentifier> {
    let (surface, display) = window
        .update(cx, |_, window, _| handles(window))
        .ok()
        .flatten()?;
    WindowIdentifier::from_raw_handle(&surface, Some(&display)).await
}

impl Shell {
    fn print_window(&self, document: u32) -> Option<AnyWindowHandle> {
        if self.auth.is_some() || self.print_target() != Some(document) {
            return None;
        }
        self.auth_window(AuthOwner::Document(document))
    }

    pub(crate) fn print_target(&self) -> Option<u32> {
        self.popup
            .as_ref()
            .map(|popup| popup.document)
            .or_else(|| self.page_input())
    }

    pub(crate) fn print_started(
        &mut self,
        document: u32,
        id: u32,
        selection: bool,
        cx: &mut Context<Self>,
    ) {
        let window = self.print_window(document);
        let opened = window.and_then(|window| Some((window, self.prints.open(document, id)?)));
        let Some((window, files)) = opened else {
            return self
                .page
                .send(format!("print-reply {document} {id} cancel"));
        };
        if self.fullscreen_document() == Some(document) {
            self.exit_fullscreen(true, cx);
        }
        let generation = self.page.generation;
        cx.spawn(async move |this, cx| {
            let identifier = identify(window, cx).await;
            let parent = identifier.as_ref().map(ToString::to_string);
            let approve = |layout: Layout| {
                this.update(cx, |shell, _| {
                    shell.page.generation == generation && shell.print_approved(id, &layout)
                })
                .unwrap_or(false)
            };
            let parent = parent.as_deref().unwrap_or_default();
            let result = run(parent, selection, files, approve).await;
            let _ = this.update(cx, |shell, cx| {
                if shell.page.generation == generation
                    && let Some(print) = shell.prints.end(id)
                    && !print.approved
                {
                    shell
                        .page
                        .send(format!("print-reply {document} {id} cancel"));
                }
                if let Err(message) = result {
                    shell.notice(message);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn print_approved(&mut self, id: u32, layout: &Layout) -> bool {
        let Ok(settings) = serde_json::to_string(layout) else {
            return false;
        };
        let Some(document) = self.prints.approve(id) else {
            return false;
        };
        self.page
            .send(format!("print-reply {document} {id} {settings}"));
        true
    }

    pub(crate) fn print_ready(&mut self, document: u32, id: u32) {
        let Some(run) = self.page.run() else { return };
        let file = transport::receive(&run.print_socket, document, id);
        if self
            .prints
            .0
            .get(&id)
            .is_none_or(|print| print.document != document)
        {
            return;
        }
        let Some(print) = self.prints.take_approved(id) else {
            return;
        };
        match file {
            Ok(file) => {
                let _ = print.file.try_send(file);
            }
            Err(error) => self.notice(format!("Could not read the printed page. {error}")),
        }
    }

    pub(crate) fn print_ended(&mut self, document: u32, id: u32, failed: bool) {
        if self
            .prints
            .0
            .get(&id)
            .is_none_or(|print| print.document != document)
        {
            return;
        }
        if self.prints.end(id).is_some() && failed {
            self.notice("Could not print this page.".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn properties<const N: usize>(fields: [(&str, Value<'_>); N]) -> Properties {
        fields
            .into_iter()
            .map(|(name, value)| (name.into(), value.try_into().unwrap()))
            .collect()
    }

    fn page(orientation: &str) -> Properties {
        properties([
            ("Width", 210f64.into()),
            ("Height", 297f64.into()),
            ("MarginLeft", 5f64.into()),
            ("MarginTop", 10f64.into()),
            ("MarginRight", 15f64.into()),
            ("MarginBottom", 20f64.into()),
            ("Orientation", orientation.to_owned().into()),
        ])
    }

    #[test]
    fn paper_turns_with_the_page_and_keeps_the_dialog_margins() {
        let settings = Properties::new();
        let portrait = Layout::new(&settings, &page("portrait")).unwrap();
        assert_eq!(portrait.paper, [2480, 3508]);
        assert_eq!(portrait.area, [59, 118, 2244, 3154]);
        assert!(!portrait.landscape);
        for name in ["landscape", "reverse_landscape", "reverse-landscape"] {
            let turned = Layout::new(&settings, &page(name)).unwrap();
            assert_eq!(turned.paper, [3508, 2480]);
            assert_eq!(turned.area, [59, 118, 3272, 2126]);
            assert!(turned.landscape);
        }
    }

    #[test]
    fn page_choice_follows_the_dialog_and_never_prints_unrequested_pages() {
        let choose = |pages: &str, ranges: &str| {
            let settings = properties([
                ("print-pages", pages.to_owned().into()),
                ("page-ranges", ranges.to_owned().into()),
            ]);
            Layout::new(&settings, &page("portrait")).map(|l| (l.pages, l.selection))
        };
        assert_eq!(choose("all", "0-1"), Some((vec![], false)));
        assert_eq!(choose("selection", "0-1"), Some((vec![], true)));
        assert_eq!(
            choose("ranges", "9-11,0-2,4,2-3"),
            Some((vec![[0, 4], [9, 11]], false))
        );
        for bad in ["", "3-1", "-1", "1-", "a", "0,,2", "99999999999"] {
            assert_eq!(choose("ranges", bad), None, "{bad}");
        }
        assert_eq!(choose("current", ""), None);
    }

    #[test]
    fn unusable_paper_is_refused() {
        for (name, value) in [
            ("Width", f64::NAN),
            ("Width", 0.),
            ("Height", -1.),
            ("Height", 1e9),
            ("MarginLeft", 200.),
        ] {
            let mut page = page("portrait");
            page.insert(name.into(), value.into());
            assert_eq!(Layout::new(&Properties::new(), &page), None, "{name}");
        }
        let mut incomplete = page("portrait");
        incomplete.remove("MarginTop");
        assert_eq!(Layout::new(&Properties::new(), &incomplete), None);
    }

    #[test]
    fn one_dialog_opens_at_a_time_and_an_approved_print_allows_the_next() {
        let mut prints = Prints::default();
        let files = prints.open(5, 1).unwrap();
        assert!(prints.open(5, 2).is_none());
        assert!(prints.take_approved(1).is_none());
        assert_eq!(prints.approve(1), Some(5));
        assert_eq!(prints.approve(1), None);
        let next = prints.open(6, 2).unwrap();
        assert!(prints.take_approved(1).is_some());
        assert!(prints.take_approved(1).is_none());
        assert!(files.is_closed());
        prints.end(2);
        assert!(next.is_closed());
        assert!(prints.open(6, 3).is_some());
        prints.clear();
        assert!(prints.open(6, 4).is_some());
    }
}
