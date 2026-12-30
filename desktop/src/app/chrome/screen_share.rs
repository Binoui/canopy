use super::*;
use platform::screen_share::{Answer, Surface};

const INDICATOR_HEIGHT: f32 = 42.;

impl Shell {
    pub(super) fn site_prompt_top(&self) -> Pixels {
        let top = BAR + 6.;
        if self.shares.sharing().is_some() || self.shares.choosing().is_some() {
            px(top + INDICATOR_HEIGHT + 6.)
        } else {
            px(top)
        }
    }

    pub(in crate::app) fn site_prompt(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.passkey_prompt(cx)
            .or_else(|| self.permission_popup(cx))
            .or_else(|| self.share_prompt(cx))
    }

    pub(in crate::app) fn share_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((job, focus)) = self.shares.asking() else {
            return false;
        };
        match event.keystroke.key.as_str() {
            "tab" => self.shares.focus(match focus {
                Some(Answer::Decline) => Answer::Choose,
                Some(Answer::Choose) => Answer::Decline,
                None if event.keystroke.modifiers.shift => Answer::Choose,
                None => Answer::Decline,
            }),
            "enter" | "space" if !event.is_held => {
                if let Some(answer) = focus {
                    self.share_answer(&job.clone(), answer, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn share_prompt(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (job, focus) = self.shares.asking()?;
        let c = colors(cx);
        let mut choice = |name: &'static str, answer| {
            let job = job.clone();
            labeled(
                name,
                name,
                answer == Answer::Choose,
                focus == Some(answer),
                cx,
                move |s, cx| {
                    s.share_answer(&job, answer, cx);
                    cx.notify();
                },
            )
        };
        Some(
            c.panel(12.)
                .flex()
                .flex_col()
                .absolute()
                .top(px(BAR + 6.))
                .right(px(HANG))
                .w(px(350.))
                .max_w(gpui::relative(0.94))
                .p(px(14.))
                .gap(px(8.))
                .text_size(px(13.))
                .line_height(px(20.))
                .occlude()
                .child(
                    div()
                        .font_weight(FontWeight(550.))
                        .child(job.owner.origin.as_str().to_owned()),
                )
                .child("This site wants to see your screen. Pick one screen or window in the next dialog.")
                .child(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .justify_end()
                        .child(choice("Don’t share", Answer::Decline))
                        .child(choice("Choose what to share…", Answer::Choose)),
                ),
        )
    }

    pub(in crate::app) fn share_indicator(&self, top: f32, cx: &mut Context<Self>) -> Option<Div> {
        let (job, status, action) = if let Some((job, surface)) = self.shares.sharing() {
            let status = match surface {
                Surface::Screen => "Sharing your screen",
                Surface::Window => "Sharing a window",
            };
            (job, status, "Stop sharing")
        } else {
            (self.shares.choosing()?, "Choosing what to share", "Cancel")
        };
        let job = job.clone();
        let c = colors(cx);
        Some(
            row()
                .absolute()
                .top(px(top))
                .left_0()
                .w_full()
                .justify_center()
                .child(
                    c.panel(10.)
                        .flex()
                        .items_center()
                        .h(px(INDICATOR_HEIGHT))
                        .max_w(gpui::relative(0.94))
                        .gap(px(8.))
                        .p(px(4.))
                        .pl(px(10.))
                        .text_size(px(12.5))
                        .text_color(rgb(c.text))
                        .occlude()
                        .child(icon("capture", 15., c.danger))
                        .child(
                            stack()
                                .line_height(px(16.))
                                .child(
                                    label(job.owner.origin.as_str().to_owned())
                                        .text_ellipsis_start()
                                        .font_weight(FontWeight(550.)),
                                )
                                .child(label(status)),
                        )
                        .child(
                            clickable("stop-share", cx, move |s, cx| s.stop_share(&job, cx))
                                .flex_shrink_0()
                                .h(px(26.))
                                .px(px(10.))
                                .bg(rgb(c.danger))
                                .text_color(rgb(c.bg))
                                .font_weight(FontWeight(600.))
                                .child(action),
                        ),
                ),
        )
    }
}
