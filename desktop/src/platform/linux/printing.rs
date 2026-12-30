mod jobs;
mod layout;
mod pages;
mod portal;
pub(in crate::app) mod transport;

use super::parent;
use crate::app::Shell;
use canopy_desktop::page::AuthOwner;
use gpui::{AnyWindowHandle, Context, Window, WindowId};
pub(crate) use jobs::Prints;
use jobs::{Job, Owner};
use layout::Layout;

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
        if !self.prints.watching() {
            return;
        }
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
        if self.prints.contains(job) {
            return;
        }
        let Some(files) = self.prints.open(job) else {
            return self.cancel_print(document, id);
        };
        self.focus_page();
        if self.fullscreen_document() == Some(document) {
            self.exit_fullscreen(true, cx);
        }
        cx.spawn(async move |this, cx| {
            let identifier = parent::identify(window, cx).await;
            let live = window
                .update(cx, |_, window, _| window.is_window_active())
                .unwrap_or(false);
            let approve = |approval: portal::Approval<'_>| {
                this.update(cx, |shell, _| {
                    if shell.print_owner(document).map(|(owner, _)| owner) != Some(job.owner) {
                        return false;
                    }
                    match approval {
                        portal::Approval::Render(layout) => shell.print_approved(job, layout),
                        portal::Approval::SubmitRanges => {
                            if !shell.prints.filtered(job) {
                                return false;
                            }
                            shell
                                .page
                                .send(format!("print-reply {document} {id} release"));
                            true
                        }
                    }
                })
                .unwrap_or(false)
            };
            let result = if let Some(parent) = identifier.as_ref().filter(|_| live) {
                portal::run(&parent.name, selection, files, approve).await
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
        let ranged = !layout.pages.is_empty();
        if !self.prints.approve(job, ranged) {
            return false;
        }
        let filter = if ranged { "filter " } else { "" };
        self.page.send(format!(
            "print-reply {document} {} {filter}{settings}",
            job.id
        ));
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
            self.cancel_print(document, id);
            self.notice(format!("Could not read the printed page. {error}"));
        }
    }

    pub(in crate::app) fn print_ended(&mut self, document: u32, id: u32, failed: bool) {
        if self.prints.abort(self.page.generation, document, id) && failed {
            self.notice("Could not print this page.".into());
        }
    }
}
