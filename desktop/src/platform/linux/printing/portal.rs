use super::layout::Layout;
use async_channel::Receiver;
use futures_lite::{FutureExt, StreamExt};
use std::{collections::HashMap, fs::File, time::Duration};
use zbus::{
    Proxy,
    connection::Builder,
    fdo::DBusProxy,
    zvariant::{DynamicType, Fd, OwnedObjectPath, OwnedValue, Value},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const TITLE: &str = "Canopy page";
const PATIENCE: Duration = Duration::from_secs(300);
const UNCONFIRMED: &str = "Print not confirmed. Check the printer first.";

pub(super) type Properties = HashMap<String, OwnedValue>;
type Failure<T> = Result<T, String>;

fn fields(results: &mut Properties, name: &str) -> Option<Properties> {
    Properties::try_from(results.remove(name)?).ok()
}

async fn ask<B: serde::Serialize + DynamicType>(
    portal: &Proxy<'_>,
    method: &str,
    token: &str,
    body: &B,
    files: &Receiver<File>,
    dispatch: impl FnOnce(),
) -> zbus::Result<Option<(u32, Properties)>> {
    let bus = portal.connection();
    let sender = bus
        .unique_name()
        .ok_or_else(|| zbus::Error::Failure("No session bus name".into()))?
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("{PATH}/request/{sender}/{token}");
    let request = Proxy::new(
        bus,
        portal.destination(),
        path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .await?;
    let mut responses = request.receive_signal("Response").await?;
    let service = Proxy::new(bus, PORTAL, PATH, "org.freedesktop.portal.Print").await?;
    let mut owners = service.receive_owner_changed().await?;
    let owner = DBusProxy::new(bus)
        .await?
        .get_name_owner(PORTAL.try_into()?)
        .await?;
    if owner.as_str() != portal.destination().as_str() {
        return Err(zbus::Error::Failure("The print service changed".into()));
    }
    if files.is_closed() {
        return Ok(None);
    }
    dispatch();
    let started: zbus::Result<OwnedObjectPath> = portal.call(method, body).await;
    let answer = async {
        if started?.as_str() != path {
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
        let _ = files.recv().await;
        Ok(None)
    };
    let timeout = async {
        async_io::Timer::after(PATIENCE).await;
        Err(zbus::Error::Failure("The print service timed out".into()))
    };
    let result = cancelled.or(lost).or(answer).or(timeout).await;
    if !matches!(result, Ok(Some(_))) {
        let _ = request.call_noreply("Close", &()).await;
    }
    result
}

async fn submit(
    portal: &Proxy<'_>,
    parent: &str,
    token: u32,
    file: File,
    files: &Receiver<File>,
) -> Failure<()> {
    let options = HashMap::from([
        ("handle_token", Value::from("print")),
        ("modal", Value::from(true)),
        ("token", Value::from(token)),
    ]);
    let body = (parent, TITLE, Fd::from(&file), options);
    let mut dispatched = false;
    match ask(portal, "Print", "print", &body, files, || dispatched = true).await {
        Ok(Some((0 | 1, _)) | None) => Ok(()),
        Err(error) if !dispatched => Err(format!(
            "Could not send the page to the print service. {error}"
        )),
        _ => Err(UNCONFIRMED.into()),
    }
}

async fn session() -> zbus::Result<Proxy<'static>> {
    let bus = Builder::session()?
        .method_timeout(Duration::from_secs(10))
        .build()
        .await?;
    let portal = Proxy::new(&bus, PORTAL, PATH, "org.freedesktop.portal.Print").await?;
    portal.get_property::<u32>("version").await?;
    let owner = DBusProxy::new(&bus)
        .await?
        .get_name_owner(PORTAL.try_into()?)
        .await?;
    Proxy::new_owned(bus, owner, PATH, "org.freedesktop.portal.Print").await
}

pub(super) async fn run(
    parent: &str,
    selection: bool,
    files: Receiver<File>,
    approve: impl FnOnce(Layout) -> bool,
) -> Failure<()> {
    let unavailable = |error| format!("Printing is not available. {error}");
    let startup = async {
        async_io::Timer::after(Duration::from_secs(15)).await;
        Err(zbus::Error::Failure(
            "The print service did not start".into(),
        ))
    };
    let portal = session().or(startup).await.map_err(unavailable)?;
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
    let mut results = match ask(&portal, "PreparePrint", "prepare", &body, &files, || {}).await {
        Ok(Some((0, results))) => results,
        Ok(Some((1, _)) | None) => return Ok(()),
        Ok(Some((2, _))) => return Err("Nothing was sent to the printer.".into()),
        Ok(Some(_)) => return Err("The print service returned an unknown response.".into()),
        Err(error) => return Err(unavailable(error)),
    };
    let token = results.get("token").and_then(|v| u32::try_from(v).ok());
    let settings = fields(&mut results, "settings");
    let page = fields(&mut results, "page-setup");
    let (Some(token), Some(settings), Some(page)) = (token, settings, page) else {
        return Err("The print service returned incomplete settings.".into());
    };
    let layout = Layout::new(&settings, &page, selection)
        .ok_or("These print settings are not supported.")?;
    if !approve(layout) {
        return Ok(());
    }
    let file = async { files.recv().await.ok().map(Some) };
    let timeout = async {
        async_io::Timer::after(PATIENCE).await;
        Some(None)
    };
    match file.or(timeout).await {
        Some(Some(file)) => submit(&portal, parent, token, file, &files).await,
        Some(None) => Err("The page took too long to print.".into()),
        None => Ok(()),
    }
}
