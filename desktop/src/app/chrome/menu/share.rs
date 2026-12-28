use super::*;
use qrcode::QrCode;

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
            .child(panel_head("Share link", "close-share", cx, |s, cx| {
                s.menu = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("shared-link")
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .truncate()
                    .child(address.clone())
                    .tooltip(move |_, cx| cx.new(|_| Tip(address.clone())).into()),
            );
        let Some(code) = self.code.clone() else {
            return header.child("This address is too long for a QR code.");
        };
        header = header.child(row().justify_center().child(qr_image(code, 208.)));
        header.child(
            c.muted()
                .flex()
                .justify_center()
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
