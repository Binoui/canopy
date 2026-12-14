use async_channel::Receiver;
use futures_lite::{StreamExt, future};
use serde_json::{Value as Json, json};
use std::{collections::HashMap, time::Duration};
use zbus::{
    Proxy,
    connection::Builder,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
type Properties = HashMap<String, OwnedValue>;

fn position(mut fields: Properties) -> Option<Json> {
    let get = |name| {
        f64::try_from(fields.get(name)?)
            .ok()
            .filter(|v| v.is_finite())
    };
    let latitude = get("Latitude").filter(|v| (-90.0..=90.0).contains(v))?;
    let longitude = get("Longitude").filter(|v| (-180.0..=180.0).contains(v))?;
    let accuracy = get("Accuracy").filter(|v| *v >= 0.0)?;
    let altitude = get("Altitude").filter(|v| *v != -f64::MAX);
    let speed = get("Speed").filter(|v| *v >= 0.0);
    let heading = get("Heading").filter(|v| (0.0..360.0).contains(v));
    let timestamp = fields
        .remove("Timestamp")
        .and_then(|v| <(u64, u64)>::try_from(v).ok())
        .and_then(|(sec, us)| sec.checked_mul(1000)?.checked_add(us / 1000))
        .unwrap_or_else(|| canopy::days::now_ms() as u64);
    Some(json!({
        "timestamp": timestamp,
        "coords": { "latitude": latitude, "longitude": longitude, "accuracy": accuracy,
            "altitude": altitude, "altitudeAccuracy": null, "speed": speed, "heading": heading }
    }))
}

pub(super) async fn serve(
    precise: bool,
    cancel: Receiver<()>,
    reply: impl FnMut(Json),
) -> zbus::Result<()> {
    let bus = Builder::session()?
        .method_timeout(Duration::from_secs(10))
        .build()
        .await?;
    let portal = Proxy::new(&bus, PORTAL, PATH, "org.freedesktop.portal.Location").await?;
    let options = HashMap::from([
        ("session_handle_token", Value::from("canopy")),
        ("accuracy", Value::from(if precise { 5u32 } else { 4u32 })),
    ]);
    if cancel.is_closed() {
        return Ok(());
    }
    let handle: OwnedObjectPath = portal.call("CreateSession", &(options,)).await?;
    let session = Proxy::new(&bus, PORTAL, &handle, "org.freedesktop.portal.Session").await?;
    let result = future::or(
        async {
            let _ = cancel.recv().await;
            Ok(())
        },
        watch(&portal, &session, reply),
    )
    .await;
    let _ = session.call_noreply("Close", &()).await;
    result
}

async fn watch(
    portal: &Proxy<'_>,
    session: &Proxy<'_>,
    mut reply: impl FnMut(Json),
) -> zbus::Result<()> {
    let bus = portal.connection();
    let sender = bus
        .unique_name()
        .unwrap()
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("{PATH}/request/{sender}/canopy");
    let request = Proxy::new(bus, PORTAL, path.as_str(), "org.freedesktop.portal.Request").await?;
    let mut responses = request.receive_signal("Response").await?;
    let mut updates = portal.receive_signal("LocationUpdated").await?;
    let mut closed = session.receive_signal("Closed").await?;
    let mut owners = portal.receive_owner_changed().await?;
    let options = HashMap::from([("handle_token", Value::from("canopy"))]);
    let started: OwnedObjectPath = portal.call("Start", &(session.path(), "", options)).await?;
    if started.as_str() != path {
        return Err(zbus::Error::Failure("Unexpected location request".into()));
    }
    let disconnect = async {
        future::or(
            async {
                closed.next().await;
            },
            async {
                owners.next().await;
            },
        )
        .await;
        Err(zbus::Error::Failure("Location session closed".into()))
    };
    let fixes = async {
        let response = responses
            .next()
            .await
            .ok_or_else(|| zbus::Error::Failure("No portal response".into()))?;
        let (code, _): (u32, Properties) = response.body().deserialize()?;
        if code != 0 {
            reply(json!("denied"));
            return Ok(());
        }
        while let Some(signal) = updates.next().await {
            let (source, fields): (OwnedObjectPath, Properties) = signal.body().deserialize()?;
            if source.as_str() == session.path().as_str() {
                let fix = position(fields)
                    .ok_or_else(|| zbus::Error::Failure("Invalid location".into()))?;
                reply(fix);
            }
        }
        Err(zbus::Error::Failure("Location stream closed".into()))
    };
    future::or(disconnect, fixes).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_invalid_and_non_finite_coordinates() {
        let fix = || {
            Properties::from([
                ("Latitude".into(), 5.0.into()),
                ("Longitude".into(), 6.0.into()),
                ("Accuracy".into(), 7.0.into()),
            ])
        };
        assert_eq!(position(fix()).unwrap()["coords"]["accuracy"], 7.0);
        for (field, invalid) in [("Latitude", 91.), ("Longitude", -181.), ("Accuracy", -1.)] {
            let mut fields = fix();
            fields.remove(field);
            assert!(position(fields).is_none());
            for value in [invalid, f64::NAN, f64::INFINITY] {
                let mut fields = fix();
                fields.insert(field.into(), value.into());
                assert!(position(fields).is_none());
            }
        }
    }
}
