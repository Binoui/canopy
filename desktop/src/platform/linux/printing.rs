mod jobs;
mod layout;
mod portal;
pub(in crate::app) mod transport;

use crate::app::Shell;
use ashpd::WindowIdentifier;
use canopy_desktop::page::AuthOwner;
use gpui::{AnyWindowHandle, AsyncApp, Context, Window, WindowId};
pub(crate) use jobs::Prints;
use jobs::{Job, Owner};
use layout::Layout;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

fn handles(window: &Window) -> Option<(RawWindowHandle, RawDisplayHandle)> {
    let surface = HasWindowHandle::window_handle(window).ok()?.as_raw();
    let display = HasDisplayHandle::display_handle(window).ok()?.as_raw();
    Some((surface, display))
}

async fn identify(window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<WindowIdentifier> {
    let (surface, display) = window
        .update(cx, |_, window, _| handles(window))
        .ok()
        .flatten()?;
    WindowIdentifier::from_raw_handle(&surface, Some(&display)).await
}

impl Shell {
    fn print_owner(&self, document: u32) -> Option<(Owner, AnyWindowHandle)> {
        if self.print_target() != Some(document) {
            return None;
        }
        let window = self.auth_window(AuthOwner::Document(document))?;
        Some((
            Owner {
                generation: self.page.generation,
                window: window.window_id(),
                document,
            },
            window,
        ))
    }

    pub(in crate::app) fn activate_print(&mut self, document: u32, window: &Window) -> bool {
        if let Some((owner, handle)) = self.print_owner(document)
            && handle == window.window_handle()
            && window.is_window_active()
        {
            return self.prints.activate(owner);
        }
        false
    }

    pub(in crate::app) fn popup_print_input(&mut self, source: Option<u32>, document: u32) {
        if let Some((from, _)) = source.and_then(|id| self.print_owner(id)) {
            let to = Owner {
                document,
                window: self.main_window.window_id(),
                ..from
            };
            self.prints.transfer(from, to);
        } else {
            self.prints.blur(self.main_window.window_id());
        }
    }

    fn cancel_print(&mut self, document: u32, id: u32) {
        self.page
            .send(format!("print-reply {document} {id} cancel"));
    }

    pub(in crate::app) fn check_print(&mut self) {
        let current = self
            .print_target()
            .and_then(|doc| self.print_owner(doc))
            .map(|(owner, _)| owner);
        self.cancel_prints(|owner| Some(owner) != current);
    }

    pub(in crate::app) fn print_window_closed(&mut self, id: WindowId) {
        self.cancel_prints(|owner| owner.window == id);
    }

    pub(in crate::app) fn print_document_closed(&mut self, document: u32) {
        self.cancel_prints(|owner| owner.document == document);
    }

    fn cancel_prints(&mut self, stale: impl FnMut(Owner) -> bool) {
        for job in self.prints.invalidate(stale) {
            if job.owner.generation == self.page.generation {
                self.cancel_print(job.owner.document, job.id);
            }
        }
    }

    pub(in crate::app) fn print_started(
        &mut self,
        document: u32,
        id: u32,
        selection: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, window)) = self.print_owner(document) else {
            return self.cancel_print(document, id);
        };
        let job = Job { owner, id };
        let Some(files) = self.prints.open(job) else {
            return self.cancel_print(document, id);
        };
        if self.fullscreen_document() == Some(document) {
            self.exit_fullscreen(true, cx);
        }
        cx.spawn(async move |this, cx| {
            let identifier = identify(window, cx).await;
            let approve = |layout: Layout| {
                this.update(cx, |shell, _| shell.print_approved(job, &layout))
                    .unwrap_or(false)
            };
            let result = if let Some(parent) = identifier.as_ref() {
                portal::run(&parent.to_string(), selection, files, approve).await
            } else {
                Err("Could not attach the print dialog to this window.".into())
            };
            let _ = this.update(cx, |shell, cx| {
                if shell.page.generation != owner.generation {
                    return;
                }
                let Some(submitted) = shell.prints.end(job) else {
                    return;
                };
                if !submitted {
                    shell.cancel_print(document, id);
                }
                if let Err(message) = result {
                    shell.notice(message);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn print_approved(&mut self, job: Job, layout: &Layout) -> bool {
        let document = job.owner.document;
        let Ok(settings) = serde_json::to_string(layout) else {
            return false;
        };
        if self.print_owner(document).map(|(owner, _)| owner) != Some(job.owner)
            || !self.prints.approve(job)
        {
            return false;
        }
        self.page
            .send(format!("print-reply {document} {} {settings}", job.id));
        true
    }

    pub(in crate::app) fn print_ready(&mut self, document: u32, id: u32) {
        let Some(run) = self.page.run() else { return };
        let file = transport::receive(&run.print_socket, document, id);
        self.check_print();
        if let Some((owner, _)) = self.print_owner(document)
            && let Err(error) = self.prints.deliver(Job { owner, id }, file)
        {
            self.prints.end(Job { owner, id });
            self.notice(format!("Could not read the printed page. {error}"));
        }
    }

    pub(in crate::app) fn print_ended(&mut self, document: u32, id: u32, failed: bool) {
        if self.prints.abort(self.page.generation, document, id) && failed {
            self.notice("Could not print this page.".into());
        }
    }
}
