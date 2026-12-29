use gpui::{ExternalPaths, FileDropEvent, Pixels, Point};
use url::Url;
use x11rb::protocol::xproto::{GetPropertyReply, SelectionNotifyEvent, Window};

pub(super) struct Xdnd<R> {
    offer: Option<Offer<R>>,
}

struct Offer<R> {
    source: Window,
    target: Window,
    position: Point<Pixels>,
    transfer: Transfer<R>,
}

enum Transfer<R> {
    Offered,
    Pending(R, SelectionNotifyEvent),
    Ready(ExternalPaths),
    Refused,
}

impl<R> Xdnd<R> {
    pub(super) fn new() -> Self {
        Self { offer: None }
    }

    pub(super) fn enter(&mut self, source: Window, target: Window, uri_list: bool) {
        self.offer = Some(Offer {
            source,
            target,
            position: Point::default(),
            transfer: if uri_list {
                Transfer::Offered
            } else {
                Transfer::Refused
            },
        });
    }

    pub(super) fn cancel(&mut self, target: Window) {
        self.offer.take_if(|offer| offer.target == target);
    }

    pub(super) fn matches(&self, source: Window, target: Window) -> bool {
        self.offer
            .as_ref()
            .is_some_and(|offer| offer.source == source && offer.target == target)
    }

    pub(super) fn position(
        &mut self,
        position: Option<Point<Pixels>>,
        request: impl FnOnce() -> Option<(R, SelectionNotifyEvent)>,
    ) -> bool {
        let Some(offer) = &mut self.offer else {
            return false;
        };
        let Some(position) = position else {
            offer.transfer = Transfer::Refused;
            return false;
        };
        offer.position = position;
        if matches!(offer.transfer, Transfer::Offered) {
            offer.transfer = match request() {
                Some((window, expected)) => Transfer::Pending(window, expected),
                None => Transfer::Refused,
            };
        }
        !matches!(offer.transfer, Transfer::Refused)
    }

    pub(super) fn receive(
        &mut self,
        event: SelectionNotifyEvent,
        read: impl FnOnce() -> Option<GetPropertyReply>,
    ) {
        let Some(offer) = &mut self.offer else { return };
        let Transfer::Pending(_, expected) = &offer.transfer else {
            return;
        };
        if event.requestor != expected.requestor {
            return;
        }
        offer.transfer = if event.selection == expected.selection
            && event.target == expected.target
            && event.property == expected.property
            && event.time == expected.time
            && let Some(reply) = read()
            && reply.type_ == expected.target
            && reply.format == 8
            && reply.bytes_after == 0
            && let Some(paths) = file_list(&reply.value)
        {
            Transfer::Ready(paths)
        } else {
            Transfer::Refused
        };
    }

    pub(super) fn finish(&mut self) -> Option<[FileDropEvent; 2]> {
        let offer = self.offer.take()?;
        let Transfer::Ready(paths) = offer.transfer else {
            return None;
        };
        let position = offer.position;
        Some([
            FileDropEvent::Entered { position, paths },
            FileDropEvent::Submit { position },
        ])
    }
}

fn file_list(bytes: &[u8]) -> Option<ExternalPaths> {
    let paths = ExternalPaths(
        str::from_utf8(bytes)
            .ok()?
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let url = Url::parse(line).ok()?;
                if url.scheme() != "file" || url.query().is_some() || url.fragment().is_some() {
                    return None;
                }
                url.to_file_path().ok()
            })
            .collect::<Option<_>>()?,
    );
    (!paths.paths().is_empty()).then_some(paths)
}
