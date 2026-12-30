use super::*;
use canopy_desktop::page::PasskeyOperation;
use platform::passkeys::Phase;

impl Shell {
    pub(in crate::app) fn passkey_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(request) = &mut self.passkey else {
            return false;
        };
        if request.job.owner.window != window.window_handle().window_id()
            || !window.is_window_active()
        {
            return false;
        }
        if event.keystroke.key == "escape" {
            self.cancel_passkey();
            return true;
        }
        let Phase::Asking { focus, .. } = &mut request.phase else {
            return matches!(event.keystroke.key.as_str(), "tab" | "enter" | "space");
        };
        match event.keystroke.key.as_str() {
            "tab" if !event.is_held => {
                *focus = Some(focus.map_or(event.keystroke.modifiers.shift, |choice| !choice))
            }
            "enter" | "space" if !event.is_held => {
                if let Some(allow) = *focus {
                    let job = request.job.clone();
                    self.answer_passkey(&job, allow, cx);
                }
            }
            "tab" | "enter" | "space" => {}
            _ => {
                *focus = None;
                return false;
            }
        }
        true
    }

    pub(super) fn passkey_prompt(&self, cx: &mut Context<Self>) -> Option<Div> {
        let request = self.passkey.as_ref()?;
        let job = &request.job;
        let (title, action) = match job.operation {
            PasskeyOperation::Create => ("Create a passkey", "Create passkey"),
            PasskeyOperation::Get => ("Sign in with a passkey", "Sign in"),
        };
        let mut choice = |name: &'static str, allow| {
            let job = job.clone();
            let focused =
                matches!(request.phase, Phase::Asking { focus: Some(value), .. } if value == allow);
            labeled(
                (name, job.id as usize),
                name,
                allow,
                focused,
                cx,
                move |s, cx| s.answer_passkey(&job, allow, cx),
            )
        };
        let mut buttons = row()
            .flex_wrap()
            .gap(px(8.))
            .justify_end()
            .child(choice("Cancel", false));
        let body = match request.phase {
            Phase::Asking { .. } => {
                buttons = buttons.child(choice(action, true));
                "Use your USB security key?"
            }
            Phase::Confirming(_) | Phase::Verifying { .. } => "Verify on your USB security key.",
        };
        Some(
            colors(cx)
                .panel(12.)
                .flex()
                .flex_col()
                .absolute()
                .top(self.site_prompt_top())
                .right(px(HANG))
                .w(px(380.))
                .max_w(gpui::relative(0.94))
                .p(px(14.))
                .gap(px(8.))
                .text_size(px(13.))
                .line_height(px(20.))
                .occlude()
                .child(div().font_weight(FontWeight(550.)).child(title))
                .child(div().min_w_0().child(job.owner.origin.as_str().to_owned()))
                .child(div().min_w_0().child(format!("Passkey for {}", job.rp)))
                .child(body)
                .child(buttons),
        )
    }
}
