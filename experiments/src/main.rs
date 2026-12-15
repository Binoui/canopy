use canopy_desktop::page;
#[path = "../sites.rs"]
mod sites;
mod smoke;
use sites::SITES;

use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Point, QuitMode, ScrollEvent, Window, WindowBounds,
    WindowOptions, div, img, prelude::*, px, rgb,
};
use page::{Page, Source, Update};
use std::{
    process::Command,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const RAIL: f32 = 218.;
const BAR: f32 = 52.;
const SECTIONS: [&str; 3] = ["The last light", "Above the treeline", "The walk home"];

struct Probe {
    page: Page,
    live: bool,
    focus: FocusHandle,
    pressed: bool,
    pointer: Option<Point<Pixels>>,
    frame: Option<Update>,
    requested: (u32, u32),
    menu: bool,
    section: usize,
    first_frame: Option<Instant>,
    samples: Vec<u32>,
    scene_us: Vec<u64>,
    sample_size: (u32, u32),
    // Count frames actually handed to the GPUI scene, not display refreshes.
    last_image: Option<gpui::ImageId>,
    presented: usize,
}

impl Probe {
    fn new(
        command: Command,
        smoke: bool,
        live: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (page, frames) = if std::env::var("CANOPY_GPU").as_deref() == Ok("1")
            && std::path::Path::new(command.get_program()).ends_with("cef/helper")
            && !live
        {
            Page::spawn_cef(command)
        } else {
            Page::spawn(command)
        }
        .expect("start local page helper");
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(frame) = frames.recv().await {
                let result = this.update_in(cx, |probe, window, cx| {
                    if let Some(old) = probe.frame.replace(frame) {
                        let _ = window.drop_image(old.image);
                    }
                    cx.notify();
                });
                if result.is_err() {
                    return;
                }
            }
            let _ = cx.update(|window, _| window.remove_window());
        })
        .detach();
        if smoke {
            smoke::drive(window, cx);
        }
        let focus = cx.focus_handle();
        if live {
            focus.focus(window, cx);
        }
        Self {
            page,
            live,
            focus,
            pressed: false,
            pointer: None,
            frame: None,
            requested: (0, 0),
            menu: false,
            section: 0,
            first_frame: None,
            samples: vec![],
            scene_us: vec![],
            sample_size: (0, 0),
            last_image: None,
            presented: 0,
        }
    }

    fn choose(&mut self, i: usize, cx: &mut Context<Self>) {
        self.section = i;
        self.menu = false;
        self.page.send(if self.live {
            format!("site {}", SITES[i].1)
        } else {
            format!("section {i}")
        });
        cx.notify();
    }

    fn nav(
        &self,
        label: &'static str,
        action: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .id(action)
            .text_sm()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(0x38695b)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = false;
                this.page.send(action.to_owned());
                cx.notify();
            }))
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if self.menu {
            if stroke.key == "escape" {
                self.menu = false;
                cx.notify();
            }
            return;
        }
        if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
            return;
        }
        if let Some(input) = canopy_desktop::key_input(stroke) {
            self.page.send(input);
        }
    }

    fn record(&mut self) {
        let Some(frame) = &self.frame else { return };
        if self.last_image == Some(frame.image.id) {
            return;
        }
        self.last_image = Some(frame.image.id);
        self.presented += 1;
        if self.sample_size != frame.size {
            self.samples.clear();
            self.scene_us.clear();
            self.first_frame = None;
            self.sample_size = frame.size;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        self.scene_us.push(now.saturating_sub(frame.started_us));
        let start = *self.first_frame.get_or_insert_with(Instant::now);
        self.samples.push(frame.read_us);
        if self.scene_us.len() == 60 {
            let callback = if frame.source == Source::CefPaint {
                "CEF OnPaint".to_string()
            } else if frame.source == Source::CefTexture {
                "CEF OnAcceleratedPaint".to_string()
            } else {
                let engine = match frame.source {
                    Source::Servo => "Servo",
                    _ => "WPE",
                };
                self.samples.sort_unstable();
                format!(
                    "readback {:.2} / {:.2} ms | {engine} callback",
                    self.samples[29] as f32 / 1000.,
                    self.samples[56] as f32 / 1000.
                )
            };
            self.scene_us.sort_unstable();
            eprintln!(
                "{}x{} | 60 GPUI scene updates in {:.2}s | {callback} to GPUI scene median / p95 {:.2} / {:.2} ms",
                frame.size.0,
                frame.size.1,
                start.elapsed().as_secs_f32(),
                self.scene_us[29] as f32 / 1000.,
                self.scene_us[56] as f32 / 1000.
            );
            self.samples.clear();
            self.scene_us.clear();
            self.first_frame = Some(Instant::now());
        }
    }

    fn row(&self, i: usize, menu: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = if self.live {
            self.frame
                .as_ref()
                .and_then(|frame| frame.origin.as_deref())
                .is_some_and(|origin| {
                    SITES[i]
                        .1
                        .strip_prefix(origin)
                        .is_some_and(|rest| rest.starts_with('/'))
                })
        } else {
            self.section == i
        };
        div()
            .id((if menu { "menu" } else { "rail" }, i))
            .flex()
            .items_center()
            .h(px(38.))
            .px_3()
            .gap_3()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .bg(rgb(if active {
                0xd9ebe2
            } else if menu {
                0xffffff
            } else {
                0xf1f5f1
            }))
            .hover(|style| style.bg(rgb(0xe1eee6)))
            .child(div().text_color(rgb(0x648270)).child(format!("0{}", i + 1)))
            .child(if self.live { SITES[i].0 } else { SECTIONS[i] })
            .on_click(cx.listener(move |this, _, _, cx| this.choose(i, cx)))
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let w = (f32::from(size.width) - RAIL).max(1.);
        let h = (f32::from(size.height) - BAR).max(1.);
        let target = (w.min(3840.) as u32, h.min(2160.) as u32);
        if target != self.requested {
            self.requested = target;
            self.page.send(format!("resize {} {}", target.0, target.1));
        }
        self.record();
        let frame = self.frame.as_ref();
        let count = if self.live {
            SITES.len()
        } else {
            SECTIONS.len()
        };
        let address = frame
            .and_then(|f| f.origin.as_deref())
            .filter(|s| !s.is_empty() && *s != "null")
            .unwrap_or("Opening site…");
        let badge = match frame.map(|f| f.source) {
            None => "Opening page",
            Some(Source::WpeDmaBuf) => "WPE · DMA-BUF readback",
            Some(Source::WpeShm) => "WPE · Shared memory",
            Some(Source::CefPaint | Source::Servo) if self.live => "Temporary session",
            Some(Source::CefPaint) => "CEF · BGRA frames",
            Some(Source::CefTexture) => "CEF · GPU textures",
            Some(Source::Servo) => "Servo · GL readback",
        };
        let (fw, fh) = frame.map_or(target, |f| f.size);
        let local = move |p: Point<Pixels>| {
            (
                (f32::from(p.x) - RAIL) * fw as f32 / w,
                (f32::from(p.y) - BAR) * fh as f32 / h,
            )
        };
        let surface = div()
            .absolute()
            .left(px(RAIL))
            .top(px(BAR))
            .w(px(w))
            .h(px(h))
            .overflow_hidden()
            .bg(rgb(0xfffcf5))
            .children(frame.map(|f| img(f.image.clone()).size_full().object_fit(ObjectFit::Fill)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if this.menu {
                        this.menu = false;
                        cx.notify();
                        return;
                    }
                    let (x, y) = local(event.position);
                    if this.live {
                        this.pressed = true;
                        this.page.send(format!("down {x} {y}"));
                    } else {
                        this.page.send(format!("click {x} {y}"));
                    }
                }),
            )
            .when(self.live, |surface| {
                surface.on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, _| {
                    if !this.menu && this.pointer != Some(event.position) {
                        this.pointer = Some(event.position);
                        let (x, y) = local(event.position);
                        this.page.send(format!("move {x} {y}"));
                    }
                }))
            })
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, _| {
                if this.menu {
                    return;
                }
                let (x, y) = local(event.position);
                let delta = f32::from(event.delta.pixel_delta(px(40.)).y);
                this.page.send(format!("scroll {x} {y} {delta}"));
            }));
        let bar = div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(BAR))
            .px_5()
            .bg(rgb(0x173e36))
            .text_color(rgb(0xe5f2e9))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .flex_1()
                    .gap_3()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_lg()
                            .child("Canopy"),
                    )
                    .when(self.live, |bar| {
                        bar.child(self.nav("Back", "back", cx))
                            .child(self.nav("Forward", "forward", cx))
                            .child(self.nav("Reload", "reload", cx))
                    })
                    .child(
                        div()
                            .text_sm()
                            .min_w_0()
                            .truncate()
                            .mr_2()
                            .text_color(rgb(0xb7d2c4))
                            .child(if self.live {
                                address.to_owned()
                            } else {
                                "GPUI  /  Local preview".to_owned()
                            }),
                    ),
            )
            .child(
                div()
                    .id("contents")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(0x2a574d))
                    .hover(|s| s.bg(rgb(0x38695b)))
                    .text_sm()
                    .child(if self.menu {
                        "Close   ×"
                    } else if self.live {
                        "Sites  ▾"
                    } else {
                        "Contents  ▾"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = !this.menu;
                        eprintln!(
                            "GPUI overlay {}",
                            if this.menu { "opened" } else { "closed" }
                        );
                        cx.notify();
                    })),
            );
        let rail = div()
            .absolute()
            .left_0()
            .top(px(BAR))
            .bottom_0()
            .w(px(RAIL))
            .flex()
            .flex_col()
            .p_3()
            .bg(rgb(0xf1f5f1))
            .border_r_1()
            .border_color(rgb(0xdfe7de))
            .child(
                div()
                    .p_3()
                    .text_xs()
                    .text_color(rgb(0x607869))
                    .child(if self.live {
                        "TRY A WEBSITE"
                    } else {
                        "FIELD NOTES"
                    }),
            )
            .children((0..count).map(|i| self.row(i, false, cx)))
            .child(div().flex_1())
            .child(
                div()
                    .p_3()
                    .text_xs()
                    .text_color(rgb(0x607869))
                    .when(self.live, |footer| {
                        footer
                            .child(div().text_color(rgb(0x183e36)).child(
                                match frame.map(|f| f.source) {
                                    Some(Source::CefPaint | Source::CefTexture) => "CEF preview",
                                    Some(Source::Servo) => "Servo preview",
                                    _ => "Website preview",
                                },
                            ))
                            .child(div().mb_3().child("Stay signed out"))
                    })
                    .child(div().child(badge))
                    .child(div().child(format!("{fw} × {fh}"))),
            );
        div()
            .relative()
            .when(self.live, |root| {
                root.track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseUpEvent, _, _| {
                            if this.pressed {
                                this.pressed = false;
                                let (x, y) = local(event.position);
                                this.page.send(format!("up {x} {y}"));
                            }
                        }),
                    )
            })
            .size_full()
            .text_color(rgb(0x183e36))
            .child(bar)
            .child(rail)
            .child(surface)
            .when(self.menu, |ui| {
                ui.child(
                    div()
                        .absolute()
                        .top(px(BAR + 6.))
                        .right(px(14.))
                        .w(px(236.))
                        .p_2()
                        .rounded_lg()
                        .bg(rgb(0xffffff))
                        .shadow_lg()
                        .border_1()
                        .border_color(rgb(0xcfdad3))
                        .occlude()
                        .children((0..count).map(|i| self.row(i, true, cx))),
                )
            })
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    let smoke = args.next_if(|arg| arg == "--smoke").is_some();
    let live = args.next_if(|arg| arg == "--sites").is_some();
    assert!(
        args.next().is_some_and(|s| s == "--"),
        "usage: probe [--smoke|--sites] -- HELPER [ARGS]"
    );
    let mut command = Command::new(args.next().expect("page helper"));
    command.args(args);
    if live {
        // Start on the first site so a blank page can't race the first navigation.
        command.arg(format!("--sites={}", SITES[0].1));
    }
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            eprintln!("GPUI display {}", cx.compositor_name());
            let bounds = Bounds::centered(None, gpui::size(px(1120.), px(720.)), cx);
            let open = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(gpui::size(px(650.), px(if live { 490. } else { 420. }))),
                    app_id: Some("dev.binoui.canopy.probe".into()),
                    focus: !smoke,
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_window_title("Canopy — GPUI preview");
                    eprintln!("GPUI adapter {:?}", window.gpu_specs());
                    cx.new(|cx| Probe::new(command, smoke, live, window, cx))
                },
            );
            cx.spawn(async move |_cx| {
                open.await.expect("open GPUI window");
            })
            .detach();
        });

    #[cfg(target_os = "linux")]
    canopy_desktop::wait_for_atlas();
}
