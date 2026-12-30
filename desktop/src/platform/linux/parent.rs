use gpui::{AnyWindowHandle, AsyncApp, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::time::{Duration, Instant};
use wayland_backend::sys::client::{Backend, ObjectId};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_callback, wl_registry, wl_surface::WlSurface},
};
use wayland_protocols::xdg::foreign::{
    zv1::client::{
        zxdg_exported_v1::{self, ZxdgExportedV1},
        zxdg_exporter_v1::ZxdgExporterV1,
    },
    zv2::client::{
        zxdg_exported_v2::{self, ZxdgExportedV2},
        zxdg_exporter_v2::ZxdgExporterV2,
    },
};

pub(super) struct Parent {
    pub name: String,
    _export: Option<(Export, Connection)>,
}

enum Export {
    V1(ZxdgExportedV1),
    V2(ZxdgExportedV2),
}

impl Drop for Export {
    fn drop(&mut self) {
        match self {
            Self::V1(export) => export.destroy(),
            Self::V2(export) => export.destroy(),
        }
    }
}

#[derive(Default)]
struct State {
    v1: Option<u32>,
    v2: Option<u32>,
    ready: bool,
    handle: Option<String>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "zxdg_exporter_v2" => state.v2 = Some(name),
                "zxdg_exporter_v1" => state.v1 = Some(name),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.ready = true;
    }
}

wayland_client::delegate_noop!(State: ignore ZxdgExporterV1);
wayland_client::delegate_noop!(State: ignore ZxdgExporterV2);

impl Dispatch<ZxdgExportedV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgExportedV1,
        event: zxdg_exported_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v1::Event::Handle { handle } = event {
            state.handle = Some(handle);
        }
    }
}

impl Dispatch<ZxdgExportedV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            state.handle = Some(handle);
        }
    }
}

enum Display {
    X11(libc::c_ulong),
    Wayland(Connection),
}

fn display(window: &Window) -> Option<Display> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) if handle.window != 0 => Some(Display::X11(handle.window)),
        RawWindowHandle::Xcb(handle) => Some(Display::X11(handle.window.get().into())),
        RawWindowHandle::Wayland(_) => {
            let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
                return None;
            };
            let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
            Some(Display::Wayland(Connection::from_backend(backend)))
        }
        _ => None,
    }
}

pub(super) async fn identify(window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<Parent> {
    let display = window.update(cx, |_, window, _| display(window)).ok()??;
    let connection = match display {
        Display::X11(id) => {
            return Some(Parent {
                name: format!("x11:{id:x}"),
                _export: None,
            });
        }
        Display::Wayland(connection) => connection,
    };
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let registry = connection.display().get_registry(&handle, ());
    connection.display().sync(&handle, ());
    let mut state = State::default();
    let mut export = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        connection.flush().ok()?;
        async_io::Timer::after(Duration::from_millis(8)).await;
        queue.dispatch_pending(&mut state).ok()?;
        if state.ready && export.is_none() {
            export = window
                .update(cx, |_, window, _| {
                    let RawWindowHandle::Wayland(raw) =
                        HasWindowHandle::window_handle(window).ok()?.as_raw()
                    else {
                        return None;
                    };
                    let id = unsafe {
                        ObjectId::from_ptr(WlSurface::interface(), raw.surface.as_ptr().cast())
                    }
                    .ok()?;
                    let surface = WlSurface::from_id(&connection, id).ok()?;
                    if let Some(name) = state.v2 {
                        let exporter: ZxdgExporterV2 = registry.bind(name, 1, &handle, ());
                        let exported = exporter.export_toplevel(&surface, &handle, ());
                        exporter.destroy();
                        Some(Export::V2(exported))
                    } else {
                        let exporter: ZxdgExporterV1 = registry.bind(state.v1?, 1, &handle, ());
                        let exported = exporter.export(&surface, &handle, ());
                        exporter.destroy();
                        Some(Export::V1(exported))
                    }
                })
                .ok()?;
            export.as_ref()?;
        }
        if let Some(name) = state.handle.take().filter(|name| !name.is_empty()) {
            return Some(Parent {
                name: format!("wayland:{name}"),
                _export: Some((export?, connection)),
            });
        }
    }
    None
}
