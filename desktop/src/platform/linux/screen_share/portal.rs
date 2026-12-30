use super::{state::Surface, stream::Target};
use async_channel::Receiver;
use futures_lite::{FutureExt, StreamExt};
use std::{
    cell::Cell,
    collections::HashMap,
    future::{Future, poll_fn},
    os::fd::OwnedFd,
    pin::pin,
    task::Poll,
    time::Duration,
};
use zbus::{
    Connection, Proxy,
    connection::Builder,
    fdo::DBusProxy,
    zvariant::{self, DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";
const TOKEN: &str = "canopy_share";
const PICKER: &str = "canopy_pick";
const SCREEN: u32 = 1;
const WINDOW: u32 = 2;
const EMBEDDED_CURSOR: u32 = 2;
const PATIENCE: Duration = Duration::from_secs(300);
const STARTUP: Duration = Duration::from_secs(15);

type Properties = HashMap<String, OwnedValue>;

#[derive(Debug, PartialEq)]
pub(super) struct Source {
    pub target: Target,
    pub size: Option<(i32, i32)>,
    pub surface: Surface,
}

pub(super) struct Choice {
    pub remote: OwnedFd,
    pub source: Source,
}

pub(super) enum Begin {
    Stale,
    Failed(String),
    Sharing(Receiver<()>),
}

#[derive(Debug, PartialEq)]
pub(super) enum End {
    Stopped,
    Cancelled,
    Refused,
    Interrupted,
    Unavailable(String),
}

impl From<zbus::Error> for End {
    fn from(error: zbus::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

impl From<zvariant::Error> for End {
    fn from(error: zvariant::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

fn unavailable<T>(reason: &str) -> Result<T, End> {
    Err(End::Unavailable(reason.into()))
}

async fn within<T>(
    limit: Duration,
    reason: &str,
    work: impl Future<Output = Result<T, End>>,
) -> Result<T, End> {
    work.or(async {
        async_io::Timer::after(limit).await;
        unavailable(reason)
    })
    .await
}

async fn until_stopped<T>(stopped: &Receiver<()>) -> Result<T, End> {
    let _ = stopped.recv().await;
    Err(End::Stopped)
}

struct Portal {
    bus: Connection,
    service: Proxy<'static>,
    owner: String,
    sender: String,
    pending: Cell<Option<&'static str>>,
}

impl Portal {
    async fn connect() -> Result<Self, End> {
        let bus = Builder::session()?
            .method_timeout(Duration::from_secs(10))
            .build()
            .await?;
        let named = Proxy::new(&bus, PORTAL, PATH, SCREEN_CAST).await?;
        named.get_property::<u32>("version").await?;
        let owner = DBusProxy::new(&bus)
            .await?
            .get_name_owner(PORTAL.try_into().map_err(zbus::Error::from)?)
            .await
            .map_err(zbus::Error::from)?
            .to_string();
        let sender = bus
            .unique_name()
            .map(|name| name.trim_start_matches(':').replace('.', "_"));
        let Some(sender) = sender else {
            return unavailable("No session bus name");
        };
        Ok(Self {
            service: Proxy::new(&bus, owner.clone(), PATH, SCREEN_CAST).await?,
            bus,
            owner,
            sender,
            pending: Cell::new(None),
        })
    }

    fn request(&self, token: &str) -> String {
        format!("{PATH}/request/{}/{token}", self.sender)
    }

    fn session(&self) -> String {
        format!("{PATH}/session/{}/{TOKEN}", self.sender)
    }

    async fn object(&self, path: String, interface: &'static str) -> Result<Proxy<'static>, End> {
        Ok(Proxy::new(&self.bus, self.owner.clone(), path, interface).await?)
    }

    async fn ask<B: serde::Serialize + DynamicType>(
        &self,
        method: &str,
        token: &'static str,
        body: &B,
    ) -> Result<Properties, End> {
        let path = self.request(token);
        let request = self
            .object(path.clone(), "org.freedesktop.portal.Request")
            .await?;
        let mut responses = request.receive_signal("Response").await?;
        self.pending.set(Some(token));
        let handle: OwnedObjectPath = self.service.call(method, body).await?;
        if handle.as_str() != path {
            return unavailable("Unexpected portal request");
        }
        let Some(response) = responses.next().await else {
            return unavailable("No portal response");
        };
        self.pending.set(None);
        match response.body().deserialize()? {
            (0, results) => Ok(results),
            (1u32, _) => Err(End::Cancelled),
            _ => Err(End::Refused),
        }
    }

    async fn pick(&self, parent: &str) -> Result<Choice, End> {
        let types: u32 = self.service.get_property("AvailableSourceTypes").await?;
        let types = types & (SCREEN | WINDOW);
        if types == 0 {
            return unavailable("This desktop cannot share a screen or window");
        }
        let cursors: u32 = self
            .service
            .get_property("AvailableCursorModes")
            .await
            .unwrap_or(0);
        let path = self.session();
        let session = ObjectPath::try_from(path.as_str())?;
        let mut options = HashMap::from([
            ("handle_token", Value::from("canopy_sources")),
            ("types", Value::from(types)),
            ("multiple", Value::from(false)),
        ]);
        if cursors & EMBEDDED_CURSOR != 0 {
            options.insert("cursor_mode", Value::from(EMBEDDED_CURSOR));
        }
        within(
            STARTUP,
            "The screen sharing service did not answer",
            self.ask("SelectSources", "canopy_sources", &(&session, options)),
        )
        .await?;
        let options = HashMap::from([("handle_token", Value::from(PICKER))]);
        let results = within(
            PATIENCE,
            "The system picker timed out",
            self.ask("Start", PICKER, &(&session, parent, options)),
        )
        .await?;
        let source = stream(results, types)?;
        let remote: zvariant::OwnedFd = self
            .service
            .call(
                "OpenPipeWireRemote",
                &(&session, HashMap::<&str, Value>::new()),
            )
            .await?;
        Ok(Choice {
            remote: remote.into(),
            source,
        })
    }

    async fn create(&self) -> Result<(), End> {
        let options = HashMap::from([
            ("handle_token", Value::from("canopy_session")),
            ("session_handle_token", Value::from(TOKEN)),
        ]);
        let results = self
            .ask("CreateSession", "canopy_session", &(options,))
            .await?;
        let handle = match results.get("session_handle").map(|value| &**value) {
            Some(Value::Str(path)) => path.as_str(),
            Some(Value::ObjectPath(path)) => path.as_str(),
            _ => "",
        };
        if handle != self.session() {
            return unavailable("Unexpected portal session");
        }
        Ok(())
    }

    async fn close(self) {
        if let Some(token) = self.pending.get()
            && let Ok(request) = self
                .object(self.request(token), "org.freedesktop.portal.Request")
                .await
        {
            let _ = request.call_noreply("Close", &()).await;
        }
        if let Ok(session) = self
            .object(self.session(), "org.freedesktop.portal.Session")
            .await
        {
            let _ = session.call_noreply("Close", &()).await;
        }
        let _ = self.bus.close().await;
    }
}

fn stream(results: Properties, types: u32) -> Result<Source, End> {
    let Some(Value::Array(streams)) = results.get("streams").map(|value| &**value) else {
        return unavailable("The system picker returned no source");
    };
    let [Value::Structure(stream)] = streams.inner() else {
        return unavailable("The system picker must return one source");
    };
    let [Value::U32(node), Value::Dict(details)] = stream.fields() else {
        return unavailable("The system picker returned an invalid source");
    };
    if *node == 0 || *node == u32::MAX {
        return unavailable("The system picker returned an invalid node");
    }
    let surface = match details.get::<&str, u32>(&"source_type")? {
        Some(SCREEN) if types & SCREEN != 0 => Surface::Screen,
        Some(WINDOW) if types & WINDOW != 0 => Surface::Window,
        _ => return unavailable("The system picker returned an unsupported source"),
    };
    let target = match details.get::<&str, u64>(&"pipewire-serial")? {
        Some(0 | u64::MAX) => return unavailable("The system picker returned an invalid serial"),
        Some(serial) => Target::Serial(serial),
        None => Target::Node(*node),
    };
    let size = details.get::<&str, (i32, i32)>(&"size")?;
    if size.is_some_and(|(width, height)| width <= 0 || height <= 0) {
        return unavailable("The system picker returned an invalid size");
    }
    Ok(Source {
        target,
        size,
        surface,
    })
}

pub(super) async fn share(
    parent: &str,
    stopped: Receiver<()>,
    begin: impl FnOnce(Choice) -> Begin,
) -> End {
    let portal = match until_stopped(&stopped)
        .or(within(
            STARTUP,
            "The screen sharing service did not start",
            Portal::connect(),
        ))
        .await
    {
        Ok(portal) => portal,
        Err(end) => return end,
    };
    let work = async {
        let mut owners = Proxy::new(&portal.bus, PORTAL, PATH, SCREEN_CAST)
            .await?
            .receive_owner_changed()
            .await?;
        let session = portal
            .object(portal.session(), "org.freedesktop.portal.Session")
            .await?;
        let mut closed = session.receive_signal("Closed").await?;
        let current = DBusProxy::new(&portal.bus)
            .await?
            .get_name_owner(PORTAL.try_into().map_err(zbus::Error::from)?)
            .await
            .map_err(zbus::Error::from)?;
        if current.as_str() != portal.owner {
            return unavailable("The screen sharing service changed");
        }
        let lost = async {
            owners.next().await;
            End::Unavailable("The screen sharing service stopped".into())
        };
        let revoked = async {
            closed.next().await;
            End::Interrupted
        };
        let pick = async {
            within(
                STARTUP,
                "The screen sharing service did not answer",
                portal.create(),
            )
            .await?;
            portal.pick(parent).await
        };
        Err(run_session(&stopped, lost, revoked, pick, begin).await)
    };
    let result: Result<(), End> = until_stopped(&stopped).or(work).await;
    portal.close().await;
    result.err().unwrap_or(End::Stopped)
}

async fn run_session<T>(
    stopped: &Receiver<()>,
    lost: impl Future<Output = End>,
    revoked: impl Future<Output = End>,
    pick: impl Future<Output = Result<T, End>>,
    begin: impl FnOnce(T) -> Begin,
) -> End {
    let mut lost = pin!(lost);
    let mut revoked = pin!(revoked);
    let mut pick = pin!(pick);
    let selection = poll_fn(|cx| {
        if let Poll::Ready(end) = lost.as_mut().poll(cx) {
            return Poll::Ready(Err(end));
        }
        let closed = revoked.as_mut().poll(cx);
        match (pick.as_mut().poll(cx), closed) {
            (Poll::Ready(Err(end @ (End::Cancelled | End::Refused))), _) => Poll::Ready(Err(end)),
            (_, Poll::Ready(end)) => Poll::Ready(Err(end)),
            (result, _) => result,
        }
    })
    .await;
    let choice = match selection {
        Ok(choice) => choice,
        Err(end) => return end,
    };
    let sharing = async {
        if stopped.is_closed() {
            return End::Stopped;
        }
        match begin(choice) {
            Begin::Stale => End::Stopped,
            Begin::Failed(reason) => End::Unavailable(reason),
            Begin::Sharing(ended) => match ended.recv().await {
                Ok(()) => End::Stopped,
                Err(_) => End::Interrupted,
            },
        }
    };
    lost.or(revoked).or(sharing).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::{block_on, poll_once};
    use std::future::{pending, ready};

    fn must_not_start(_: ()) -> Begin {
        panic!("started a reader without a live selection")
    }

    fn immediate(session: impl Future<Output = End>) -> End {
        block_on(poll_once(session)).expect("session still pending")
    }

    #[test]
    fn picker_rejections_survive_immediate_session_closure() {
        let (_stop, stopped) = async_channel::bounded(1);
        let outcomes = [End::Cancelled, End::Refused].map(|reason| {
            let closed = ready(End::Interrupted);
            let pick = ready(Err(reason));
            immediate(run_session(
                &stopped,
                pending(),
                closed,
                pick,
                must_not_start,
            ))
        });
        assert_eq!(outcomes, [End::Cancelled, End::Refused]);
    }

    #[test]
    fn withdrawal_without_an_answer_interrupts_the_picker() {
        let (_stop, stopped) = async_channel::bounded(1);
        let closed = ready(End::Interrupted);
        let session = run_session(&stopped, pending(), closed, pending(), must_not_start);
        assert_eq!(immediate(session), End::Interrupted);
    }

    #[test]
    fn a_ready_choice_cannot_start_after_stop_service_loss_or_revocation() {
        let (stop, stopped) = async_channel::bounded(1);
        let choice = || ready(Ok(()));
        let lost = || End::Unavailable("service stopped".into());
        let closed = || ready(End::Interrupted);
        let session = run_session(&stopped, pending(), closed(), choice(), must_not_start);
        assert_eq!(immediate(session), End::Interrupted);
        let session = run_session(&stopped, ready(lost()), closed(), choice(), must_not_start);
        assert_eq!(immediate(session), lost());
        stop.close();
        let session = run_session(&stopped, pending(), pending(), choice(), must_not_start);
        assert_eq!(immediate(session), End::Stopped);
    }

    #[test]
    fn withdrawal_during_selection_is_checked_before_delivery() {
        let (_stop, stopped) = async_channel::bounded(1);
        let (close, closed) = async_channel::bounded(1);
        let revoked = async { closed.recv().await.unwrap() };
        let pick = async {
            close.try_send(End::Interrupted).unwrap();
            Ok(())
        };
        let session = run_session(&stopped, pending(), revoked, pick, must_not_start);
        assert_eq!(immediate(session), End::Interrupted);
    }

    fn results(streams: Vec<(u32, HashMap<&str, Value<'_>>)>) -> Properties {
        let value = Value::from(streams).try_into_owned().unwrap();
        HashMap::from([("streams".into(), value)])
    }

    #[test]
    fn only_one_screen_or_window_is_accepted() {
        let details = |kind: u32| {
            HashMap::from([
                ("source_type", Value::from(kind)),
                ("size", Value::from((800, 600))),
            ])
        };
        let mut screen = details(SCREEN);
        screen.insert("pipewire-serial", Value::from(123u64));
        assert_eq!(
            stream(results(vec![(42, screen)]), SCREEN).unwrap().target,
            Target::Serial(123)
        );
        assert_eq!(
            stream(results(vec![(42, details(WINDOW))]), WINDOW),
            Ok(Source {
                target: Target::Node(42),
                size: Some((800, 600)),
                surface: Surface::Window
            })
        );
        assert!(stream(results(vec![(42, details(WINDOW))]), SCREEN).is_err());
        for invalid in [Value::from(0u64), Value::from(u64::MAX), Value::from("13")] {
            let mut fields = details(SCREEN);
            fields.insert("pipewire-serial", invalid);
            assert!(stream(results(vec![(42, fields)]), SCREEN).is_err());
        }
        for bad in [
            results(vec![]),
            results(vec![(7, HashMap::new())]),
            results(vec![(0, details(SCREEN))]),
            results(vec![(u32::MAX, details(WINDOW))]),
            results(vec![(1, details(SCREEN)), (2, details(WINDOW))]),
            results(vec![(1, details(4))]),
            Properties::new(),
        ] {
            assert!(matches!(
                stream(bad, SCREEN | WINDOW),
                Err(End::Unavailable(_))
            ));
        }
    }
}
