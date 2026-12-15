use super::*;
use gpui::{canvas, fill, point, size};
use qrcode::{Color, QrCode};

pub(super) struct Share {
    address: String,
    code: Option<QrCode>,
}

impl Menu {
    pub(super) fn share(url: Url) -> Self {
        let mut menu = Self::new(0., 0.);
        let address = url.to_string();
        menu.share = Some(Share {
            code: QrCode::new(address.as_bytes()).ok(),
            address: address.clone(),
        });
        menu.add("Copy link address", Action::Copy(address));
        menu.add("Email link…", Action::Email(url));
        menu
    }
}

impl Share {
    pub(super) fn header(&self, cx: &mut Context<Shell>) -> Div {
        let c = colors(cx);
        let address = self.address.clone();
        let mut header = stack()
            .flex_shrink_0()
            .gap_2()
            .p_2()
            .child(
                row()
                    .justify_between()
                    .child(
                        label("Share link")
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.)),
                    )
                    .child(
                        button("close-share", cx, |s, cx| {
                            s.menu = None;
                            cx.notify();
                        })
                        .size(px(24.))
                        .justify_center()
                        .child(icon("close", 16., c.muted)),
                    ),
            )
            .child(
                div()
                    .id("shared-link")
                    .text_color(rgb(c.muted))
                    .truncate()
                    .child(address.clone())
                    .tooltip(move |_, cx| cx.new(|_| Tip(address.clone())).into()),
            );
        let Some(code) = self.code.clone() else {
            return header.child("This address is too long for a QR code.");
        };
        let qr = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let width = code.width();
                let scale = (f32::from(bounds.size.width) / (width + 8) as f32).floor();
                let pad = ((f32::from(bounds.size.width) - scale * width as f32) / 2.).floor();
                window.paint_quad(fill(bounds, rgb(0xffffff)));
                let origin = bounds.origin + point(px(pad), px(pad));
                for y in 0..width {
                    for x in 0..width {
                        if code[(x, y)] == Color::Dark {
                            let at = origin + point(px(x as f32 * scale), px(y as f32 * scale));
                            window.paint_quad(fill(
                                Bounds::new(at, size(px(scale), px(scale))),
                                rgb(0),
                            ));
                        }
                    }
                }
            },
        )
        .size(px(208.));
        header = header.child(row().justify_center().child(qr));
        header.child(
            row()
                .justify_center()
                .text_color(rgb(c.muted))
                .child("Scan to open on another device"),
        )
    }
}

impl Shell {
    pub(super) fn email_link(&self, url: Url, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = async_process::Command::new("xdg-email")
                .arg("--body")
                .arg(url.as_str())
                .status()
                .await;
            if !result.is_ok_and(|status| status.success()) {
                let _ = this.update(cx, |s, cx| {
                    s.notice("Could not open your email app. Try Copy link address.".into());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
