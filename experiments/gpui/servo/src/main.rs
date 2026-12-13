// One offscreen WebView. The browser and its GL context stay on this thread.
#[path = "../../sites.rs"]
mod sites;
use dpi::PhysicalSize;
use gleam::gl;
use keyboard_types::{Key, KeyState, NamedKey};
use servo::{
    ConsoleLogLevel, DevicePoint, EventLoopWaker, InputEvent, KeyboardEvent, LoadStatus, Modifiers,
    MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, NavigationRequest,
    PermissionRequest, RenderingContext, ServoBuilder, SoftwareRenderingContext, WebView,
    WebViewBuilder, WebViewDelegate, WebViewPoint, WheelDelta, WheelEvent, WheelMode,
};
use sites::SITES;
use std::cell::Cell;
use std::io::{self, BufRead, Write};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

#[derive(Clone)]
struct Waker(thread::Thread);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.unpark();
    }
}

#[derive(Default)]
struct Page {
    live: bool,
    ready: Cell<Option<SystemTime>>,
    crashed: Cell<bool>,
}

impl WebViewDelegate for Page {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.ready.set(Some(SystemTime::now()));
    }

    fn notify_page_title_changed(&self, _: WebView, title: Option<String>) {
        if !self.live
            && let Some(title) = title.filter(|s| !s.is_empty())
        {
            eprintln!("fixture {title}");
        }
    }

    fn show_console_message(&self, _: WebView, _: ConsoleLogLevel, message: String) {
        if !self.live {
            eprintln!("Servo page {message}");
        }
    }

    fn notify_load_status_changed(&self, view: WebView, status: LoadStatus) {
        if self.live
            && let Some(url) = view.url()
        {
            eprintln!("Servo {status:?} {}", url.origin().ascii_serialization());
        }
    }

    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        if self.live && !matches!(request.url.scheme(), "https" | "about" | "blob") {
            request.deny();
        }
    }

    fn request_permission(&self, _: WebView, request: PermissionRequest) {
        request.deny();
    }

    fn notify_crashed(&self, _: WebView, reason: String, _: Option<String>) {
        if self.live {
            eprintln!("Servo page crashed");
        } else {
            eprintln!("Servo page crashed ({reason})");
        }
        self.crashed.set(true);
    }
}

fn send_key(view: &WebView, token: &str) -> Option<()> {
    let key = match token {
        "enter" => Key::Named(NamedKey::Enter),
        "backspace" => Key::Named(NamedKey::Backspace),
        "escape" => Key::Named(NamedKey::Escape),
        "tab" => Key::Named(NamedKey::Tab),
        "left" => Key::Named(NamedKey::ArrowLeft),
        "right" => Key::Named(NamedKey::ArrowRight),
        "up" => Key::Named(NamedKey::ArrowUp),
        "down" => Key::Named(NamedKey::ArrowDown),
        _ => Key::Character(char::from_u32(token.parse().ok()?)?.to_string()),
    };
    for state in [KeyState::Down, KeyState::Up] {
        view.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new(
            keyboard_types::KeyboardEvent {
                key: key.clone(),
                state,
                ..Default::default()
            },
        )));
    }
    Some(())
}

fn input(view: &WebView, command: &str, live: bool) -> Option<()> {
    let mut args = command.split_whitespace();
    match args.next()? {
        "resize" => {
            let width = args.next()?.parse().ok()?;
            let height = args.next()?.parse().ok()?;
            if (1..=3840).contains(&width) && (1..=2160).contains(&height) {
                view.resize(PhysicalSize::new(width, height));
            }
        }
        "site" if live => {
            let address = args.next()?;
            let (_, url) = SITES.iter().find(|(_, url)| *url == address)?;
            view.load(Url::parse(url).ok()?);
        }
        "back" if live && view.can_go_back() => {
            view.go_back(1);
        }
        "forward" if live && view.can_go_forward() => {
            view.go_forward(1);
        }
        "reload" if live => view.reload(),
        "key" if live => send_key(view, args.next()?)?,
        "section" if !live => {
            let script = match args.next()? {
                "0" => "scrollTo(0,0)",
                "1" => "document.querySelector('#light').scrollIntoView()",
                "2" => "document.querySelector('#night').scrollIntoView()",
                _ => return None,
            };
            view.evaluate_javascript(script, |_| {});
        }
        kind @ ("click" | "scroll" | "move" | "down" | "up") => {
            let x = args.next()?.parse().ok()?;
            let y = args.next()?.parse().ok()?;
            let point = WebViewPoint::Device(DevicePoint::new(x, y));
            view.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point)));
            let button = |action| {
                view.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                    action,
                    MouseButton::Primary,
                    point,
                )));
            };
            if matches!(kind, "down" | "click") {
                button(MouseButtonAction::Down);
            }
            if matches!(kind, "up" | "click") {
                button(MouseButtonAction::Up);
            }
            if kind == "scroll" {
                let delta = args.next()?.parse::<f64>().ok()?;
                view.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                    WheelDelta {
                        x: 0.,
                        // Servo and GPUI both use positive deltas for scrolling up.
                        y: delta,
                        z: 0.,
                        mode: WheelMode::DeltaPixel,
                    },
                    point,
                    Modifiers::empty(),
                )));
            }
        }
        _ => return None,
    }
    Some(())
}

fn flip_rows(pixels: &mut [u8], stride: usize) {
    // OpenGL's first row is the bottom of the page.
    let (top, bottom) = pixels.split_at_mut(pixels.len() / stride / 2 * stride);
    for (a, b) in top
        .chunks_exact_mut(stride)
        .zip(bottom.rchunks_exact_mut(stride))
    {
        a.swap_with_slice(b);
    }
}

fn frame(
    context: &dyn RenderingContext,
    ready: SystemTime,
    pixels: &mut Vec<u8>,
    origin: Option<&str>,
) -> io::Result<()> {
    let PhysicalSize { width, height } = context.size();
    let stride = width as usize * 4;
    let start = Instant::now();
    context.prepare_for_rendering();
    let gl = context.gleam_gl_api();
    pixels.resize(stride * height as usize, 0);
    gl.read_pixels_into_buffer(
        0,
        0,
        width as i32,
        height as i32,
        gl::BGRA,
        gl::UNSIGNED_BYTE,
        pixels,
    );
    let status = gl.get_error();
    if status != gl::NO_ERROR {
        return Err(io::Error::other(format!(
            "Servo readback failed ({status:#x})"
        )));
    }
    flip_rows(pixels, stride);
    let elapsed = start.elapsed().as_micros() as u32;
    let stamp = ready
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64;
    let mut out = io::stdout().lock();
    let kind = if origin.is_some() { 4 } else { 3 };
    for word in [width, height, kind, elapsed] {
        out.write_all(&word.to_le_bytes())?;
    }
    out.write_all(&stamp.to_le_bytes())?;
    if let Some(origin) = origin {
        let length = u16::try_from(origin.len()).map_err(io::Error::other)?;
        out.write_all(&length.to_le_bytes())?;
        out.write_all(origin.as_bytes())?;
    }
    out.write_all(pixels)?;
    out.flush()
}

fn run() -> io::Result<()> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    // Servo exposes its standalone offscreen target under this name. The actual
    // renderer depends on the system GL implementation, so report it below.
    let context = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(900, 600)).expect("offscreen surface"),
    );
    context.make_current().expect("offscreen context");
    eprintln!(
        "Servo GL renderer {}",
        context.gleam_gl_api().get_string(gl::RENDERER)
    );
    let wake = Waker(thread::current());
    let servo = ServoBuilder::default()
        .event_loop_waker(Box::new(wake.clone()))
        .build();
    let argument = std::env::args().nth(1);
    let site = argument.as_deref().and_then(|s| s.strip_prefix("--sites="));
    let live = site.is_some();
    let start = site.unwrap_or("file:///tmp/fixture.html");
    let page = Rc::new(Page {
        live,
        ..Page::default()
    });
    let view = WebViewBuilder::new(&servo, context.clone())
        .url(Url::parse(start).unwrap())
        .delegate(page.clone())
        .build();
    view.set_focused(true);

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
            wake.wake();
        }
        drop(tx);
        wake.wake();
    });

    let mut pixels = Vec::new();
    loop {
        loop {
            match rx.try_recv() {
                Ok(command) => {
                    input(&view, &command, live);
                }
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        servo.spin_event_loop();
        if page.crashed.get() {
            return Err(io::Error::other("Servo crashed"));
        }
        if let Some(ready) = page.ready.take() {
            view.paint();
            let origin = live.then(|| {
                view.url()
                    .map(|u| u.origin().ascii_serialization())
                    .unwrap_or_default()
            });
            frame(&*context, ready, &mut pixels, origin.as_deref())?;
            context.present();
        }
        if view.animating() {
            thread::park_timeout(Duration::from_millis(16));
        } else {
            thread::park();
        }
    }
}

fn main() -> io::Result<()> {
    run()?;
    eprintln!("Servo shutdown complete");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_shortcuts_have_distinct_https_origins_for_the_sidebar() {
        let mut origins = std::collections::HashSet::new();
        for &(_, address) in SITES {
            let url = Url::parse(address).unwrap();
            assert_eq!(url.scheme(), "https");
            let origin = url.origin().ascii_serialization();
            assert!(address.starts_with(&format!("{origin}/")));
            assert!(origins.insert(origin));
        }
    }

    #[test]
    fn flips_whole_rows_without_reversing_pixels_or_touching_the_middle_row() {
        let mut pixels = [0, 1, 2, 3, 4, 5];
        flip_rows(&mut pixels, 2);
        assert_eq!(pixels, [4, 5, 2, 3, 0, 1]);
        flip_rows(&mut pixels[..4], 2);
        assert_eq!(pixels, [2, 3, 4, 5, 0, 1]);
    }
}
