use gpui::{Pixels, Point, Window, point, px};

// Wayland sends the destination's pointer enter just after releasing the grab.
pub(crate) fn defer_drop(cx: &gpui::App) -> bool {
    cx.compositor_name() == "Wayland"
}

pub(crate) fn destination(
    source: &Window,
    main: &Window,
    at: Point<Pixels>,
) -> Option<Point<Pixels>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};

    let xid = |win: &Window| match HasWindowHandle::window_handle(win).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    };
    let from = xid(source)?;
    let to = xid(main)?;
    let (conn, screen) = x11rb::connect(None).ok()?;
    let mut target = conn.setup().roots[screen].root;
    let device = |x: Pixels| (f32::from(x) * source.scale_factor()).round() as i16;
    // Follow the topmost child through window manager frames. A covered window is not a target.
    while target != 0 {
        let reply = conn
            .translate_coordinates(from, target, device(at.x), device(at.y))
            .ok()?
            .reply()
            .ok()?;
        if target == to {
            let logical = |x: i16| px(f32::from(x) / main.scale_factor());
            return Some(point(logical(reply.dst_x), logical(reply.dst_y)));
        }
        target = reply.child;
    }
    None
}
