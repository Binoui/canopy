#![cfg(target_os = "linux")]

#[path = "../src/linux/x11/xdnd.rs"]
mod xdnd;

use gpui::{FileDropEvent, Pixels, Point, point, px};
use std::path::Path;
use std::rc::{Rc, Weak};
use x11rb::protocol::xproto::{GetPropertyReply, SelectionNotifyEvent};
use xdnd::Xdnd;

type Drag = Xdnd<Rc<()>>;

fn position(x: f32) -> Point<Pixels> {
    point(px(x), px(180.))
}

fn request(drag: &mut Drag, id: u32) -> (SelectionNotifyEvent, Weak<()>) {
    let notify = SelectionNotifyEvent {
        requestor: id,
        selection: 2,
        target: 3,
        property: 4,
        time: 5,
        ..Default::default()
    };
    let window = Rc::new(());
    let alive = Rc::downgrade(&window);
    assert!(drag.position(Some(position(1050.)), || Some((window, notify))));
    assert!(alive.upgrade().is_some());
    (notify, alive)
}

fn files(bytes: &[u8]) -> GetPropertyReply {
    GetPropertyReply {
        type_: 3,
        format: 8,
        value: bytes.to_vec(),
        value_len: bytes.len() as u32,
        ..Default::default()
    }
}

fn delivered(drag: &mut Drag, x: f32, expected: &[&str]) {
    let Some(
        [
            FileDropEvent::Entered {
                position: entry,
                paths,
            },
            FileDropEvent::Submit { position: release },
        ],
    ) = drag.finish()
    else {
        panic!("missing drop");
    };
    assert_eq!(entry, position(x));
    assert_eq!(release, position(x));
    assert!(
        paths
            .paths()
            .iter()
            .map(|p| p.as_path())
            .eq(expected.iter().map(Path::new))
    );
    assert!(drag.finish().is_none());
}

#[test]
fn one_conversion_delivers_the_list_once_at_the_last_position() {
    let mut drag = Drag::new();
    drag.enter(10, 20, true);
    let (a, alive) = request(&mut drag, 100);
    assert!(drag.position(Some(position(900.)), || panic!()));
    drag.receive(a, || {
        Some(files(
            b"# list\r\nfile:///first%20card\r\nfile:///second\r\n",
        ))
    });
    assert!(alive.upgrade().is_none());
    drag.receive(a, || panic!());
    assert!(drag.position(Some(position(570.)), || panic!()));
    delivered(&mut drag, 570., &["/first card", "/second"]);
    drag.receive(a, || panic!());
}

#[test]
fn drop_or_leave_before_reply_cannot_start_a_drag_or_poison_a_retry() {
    for leave in [false, true] {
        for failed in [false, true] {
            let mut drag = Drag::new();
            drag.enter(10, 20, true);
            let (prior, _) = request(&mut drag, 99);
            drag.receive(prior, || Some(files(b"file:///prior")));
            delivered(&mut drag, 1050., &["/prior"]);

            drag.enter(10, 20, true);
            let (mut a, alive) = request(&mut drag, 100);
            if leave {
                drag.cancel(20);
            } else {
                assert!(drag.finish().is_none());
            }
            assert!(alive.upgrade().is_none());
            if failed {
                a.property = 0;
            }
            drag.receive(a, || panic!());
            assert!(!drag.matches(10, 20));

            drag.enter(10, 20, true);
            let (b, _) = request(&mut drag, 101);
            assert!(drag.position(Some(position(570.)), || panic!()));
            drag.receive(b, || Some(files(b"file:///retry")));
            delivered(&mut drag, 570., &["/retry"]);
        }
    }
}

#[test]
fn old_reply_cannot_supply_or_cancel_a_new_drag_even_with_the_same_source_and_time() {
    for old_first in [true, false] {
        let mut drag = Drag::new();
        drag.enter(10, 20, true);
        let (a, alive) = request(&mut drag, 100);
        drag.cancel(20);
        assert!(alive.upgrade().is_none());
        drag.enter(10, 20, true);
        let (b, _) = request(&mut drag, 101);
        if old_first {
            drag.receive(a, || panic!());
            drag.receive(SelectionNotifyEvent { property: 0, ..a }, || panic!());
        }
        drag.receive(b, || Some(files(b"file:///second")));
        drag.receive(a, || panic!());
        delivered(&mut drag, 1050., &["/second"]);
    }
}

#[test]
fn a_new_target_retires_the_previous_request_and_can_receive_the_same_file() {
    let mut drag = Drag::new();
    drag.enter(10, 20, true);
    let (a, alive) = request(&mut drag, 100);
    drag.enter(10, 21, true);
    assert!(alive.upgrade().is_none());
    assert!(!drag.matches(10, 20));
    assert!(!drag.matches(11, 21));
    assert!(drag.matches(10, 21));
    drag.cancel(20);
    drag.receive(a, || panic!());
    let (b, _) = request(&mut drag, 101);
    drag.receive(b, || Some(files(b"file:///same")));
    drag.cancel(21);
    assert!(drag.finish().is_none());
    drag.enter(10, 21, true);
    let (c, _) = request(&mut drag, 102);
    drag.receive(c, || Some(files(b"file:///same")));
    delivered(&mut drag, 1050., &["/same"]);
}

#[test]
fn invalid_notifications_never_read_an_old_property() {
    for change in [
        |e: &mut SelectionNotifyEvent| e.property = 0,
        |e: &mut SelectionNotifyEvent| e.property += 1,
        |e: &mut SelectionNotifyEvent| e.selection += 1,
        |e: &mut SelectionNotifyEvent| e.target += 1,
        |e: &mut SelectionNotifyEvent| e.time += 1,
    ] {
        let mut drag = Drag::new();
        drag.enter(10, 20, true);
        let (a, alive) = request(&mut drag, 100);
        let mut invalid = a;
        change(&mut invalid);
        drag.receive(invalid, || panic!());
        assert!(alive.upgrade().is_none());
        drag.receive(a, || panic!());
        assert!(drag.finish().is_none());
    }
}

#[test]
fn refuse_an_unavailable_position_or_conversion_and_incomplete_file_lists() {
    let mut drag = Drag::new();
    drag.enter(10, 20, false);
    assert!(!drag.position(Some(position(1.)), || panic!()));
    assert!(drag.finish().is_none());
    drag.enter(10, 20, true);
    assert!(!drag.position(Some(position(1.)), || None));
    assert!(drag.finish().is_none());
    drag.enter(10, 20, true);
    let (a, _) = request(&mut drag, 100);
    drag.receive(a, || Some(files(b"file:///first")));
    assert!(!drag.position(None, || panic!()));
    assert!(drag.finish().is_none());

    let good = files(b"file:///first");
    for reply in [
        None,
        Some(GetPropertyReply {
            type_: 0,
            ..good.clone()
        }),
        Some(GetPropertyReply {
            format: 32,
            ..good.clone()
        }),
        Some(GetPropertyReply {
            bytes_after: 1,
            ..good
        }),
        Some(files(b"")),
        Some(files(b"file:///first\nhttps://example.test/")),
        Some(files(b"https://localhost/first")),
        Some(files(b"\xff")),
    ] {
        drag.enter(10, 20, true);
        let (a, alive) = request(&mut drag, 101);
        drag.receive(a, || reply);
        assert!(alive.upgrade().is_none());
        assert!(drag.finish().is_none());
    }
}
