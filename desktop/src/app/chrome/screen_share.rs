use super::*;
use platform::screen_share::{Answer, Surface};

impl Shell {
    pub(in crate::app) fn site_prompt(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.permission_popup(cx).or_else(|| self.share_prompt(cx))
    }

    pub(in crate::app) fn share_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((job, focus)) = self.shares.asking() else {
            return false;
        };
        let id = job.id;
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_share(),
            "tab" => self.shares.focus(match focus {
                Some(Answer::Decline) => Answer::Choose,
                Some(Answer::Choose) => Answer::Decline,
                None if event.keystroke.modifiers.shift => Answer::Choose,
                None => Answer::Decline,
            }),
            "enter" | "space" if !event.is_held => {
                if let Some(answer) = focus {
                    self.share_answer(id, answer, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn share_prompt(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (job, focus) = self.shares.asking()?;
        let id = job.id;
        let c = colors(cx);
        let mut choice = |name: &'static str, answer| {
            labeled(
                name,
                name,
                answer == Answer::Choose,
                focus == Some(answer),
                cx,
                move |s, cx| {
                    s.share_answer(id, answer, cx);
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
                .max_w_full()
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
                        .gap(px(8.))
                        .justify_end()
                        .child(choice("Don’t share", Answer::Decline))
                        .child(choice("Choose what to share…", Answer::Choose)),
                ),
        )
    }

    pub(in crate::app) fn share_indicator(&self, top: f32, cx: &mut Context<Self>) -> Option<Div> {
        let (job, surface) = self.shares.sharing()?;
        let c = colors(cx);
        let source = match surface {
            Surface::Screen => "your screen",
            Surface::Window => "a window",
        };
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
                        .max_w(gpui::relative(0.94))
                        .gap(px(8.))
                        .p(px(4.))
                        .pl(px(10.))
                        .text_size(px(12.5))
                        .text_color(rgb(c.text))
                        .occlude()
                        .child(icon("capture", 15., c.danger))
                        .child(
                            label(job.owner.origin.as_str().to_owned())
                                .font_weight(FontWeight(550.)),
                        )
                        .child(div().flex_shrink_0().child(format!("can see {source}")))
                        .child(
                            clickable("stop-share", cx, Self::stop_share)
                                .flex_shrink_0()
                                .h(px(26.))
                                .px(px(10.))
                                .bg(rgb(c.danger))
                                .text_color(rgb(c.bg))
                                .font_weight(FontWeight(600.))
                                .child("Stop sharing"),
                        ),
                ),
        )
    }
}
