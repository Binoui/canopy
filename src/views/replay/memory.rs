use super::*;

fn capture_json(
    url: &str,
    title: &str,
    text: &str,
    citation: Option<&str>,
    blocked: bool,
) -> String {
    serde_json::json!({
        "document_url": url,
        "title": title,
        "text": text,
        "citation_url": citation,
        "blocked": blocked,
    })
    .to_string()
}

fn capture_tickets(update: &Update) -> Vec<(CaptureTicket, CaptureKind)> {
    update
        .engine
        .iter()
        .filter_map(|effect| match effect {
            EngineEffect::Capture { ticket, kind } => Some((ticket.clone(), *kind)),
            _ => None,
        })
        .collect()
}

#[test]
fn auto_capture_runs_once_per_document_and_updates_has_saved_text_without_bumping_revision() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    let rev_before = phone.frame.as_ref().unwrap().revision;
    assert!(!phone.showing().has_saved_text);
    assert!(phone.frame.as_ref().unwrap().capture_enabled);

    let finished = phone.finish(view, EXAMPLE);
    let tickets = capture_tickets(&finished);
    assert_eq!(tickets.len(), 1);
    let (ticket, kind) = tickets[0].clone();
    assert_eq!(kind, CaptureKind::Page);
    assert_eq!(ticket.expected_url, url(EXAMPLE));
    assert_eq!(Some(ticket.document), phone.showing().document);

    let second_finish = phone.finish(view, EXAMPLE);
    assert!(
        capture_tickets(&second_finish).is_empty(),
        "second Finished on the same document must not emit another auto capture"
    );

    let saved = phone.send(Input::Captured {
        ticket: ticket.clone(),
        raw_json: capture_json(EXAMPLE, "Example", "Botanical notes on cedar", None, false),
    });
    let frame = saved
        .frame
        .expect("has_saved_text transition emits a frame update");
    assert_eq!(
        frame.revision, rev_before,
        "capture save must not bump forest revision"
    );
    assert!(frame.showing.unwrap().has_saved_text);

    let duplicate = phone.send(Input::Captured {
        ticket,
        raw_json: capture_json(EXAMPLE, "Example", "Different duplicate body", None, false),
    });
    assert!(duplicate.frame.is_none());

    let page = phone.showing().page.as_ref().unwrap().id;
    let captures = phone.views.browser.captures(page).unwrap();
    assert_eq!(captures.len(), 1);
    assert_eq!(captures[0].text, "Botanical notes on cedar");
}

#[test]
fn finished_during_committing_and_listener_paths_emit_auto_capture() {
    let mut classic = Phone::new();
    let view = classic.type_address(EXAMPLE, AddressScope::NewTree);
    classic.start(view, EXAMPLE);
    let early_finish = classic.finish(view, EXAMPLE);
    assert!(capture_tickets(&early_finish).is_empty());
    let committed = classic.history_push(view, EXAMPLE);
    assert_eq!(capture_tickets(&committed).len(), 1);

    let mut listener_phone = Phone::new();
    listener_phone.listener = true;
    let view = listener_phone.type_address(EXAMPLE, AddressScope::NewTree);
    listener_phone.observe(
        view,
        Observation::NavigationStarted {
            navigation: 1,
            url: url(EXAMPLE),
            flags: NavigationFlags::default(),
        },
    );
    listener_phone.lists.insert(view, (vec![url(EXAMPLE)], 0));
    let completed = listener_phone.observe(
        view,
        Observation::NavigationCompleted {
            navigation: 1,
            url: url(EXAMPLE),
            flags: NavigationFlags::default(),
            end: NavigationEnd::Committed { page: Some(10) },
            history: listener_phone.history(view),
        },
    );
    assert!(capture_tickets(&completed).is_empty());
    let finished = listener_phone.finish(view, EXAMPLE);
    assert_eq!(capture_tickets(&finished).len(), 1);
}

#[test]
fn disabling_capture_skips_auto_capture_persists_and_reenabling_captures_active_page() {
    let mut phone = Phone::new();
    let off = phone.send(Input::SetCaptureEnabled(false));
    assert!(!off.frame.unwrap().capture_enabled);
    assert!(!phone.views.browser.capture_enabled().unwrap());

    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    let finished = phone.finish(view, EXAMPLE);
    assert!(capture_tickets(&finished).is_empty());

    let mut phone = phone.restart();
    assert!(!phone.frame.as_ref().unwrap().capture_enabled);
    let view = phone.shown.expect("reopened view");
    phone.ack();
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    let finished = phone.finish(view, EXAMPLE);
    assert!(capture_tickets(&finished).is_empty());

    let on = phone.send(Input::SetCaptureEnabled(true));
    assert!(on.frame.as_ref().unwrap().capture_enabled);
    let tickets = capture_tickets(&on);
    assert_eq!(tickets.len(), 1);
    assert_eq!(tickets[0].1, CaptureKind::Page);
    assert_eq!(tickets[0].0.expected_url, url(EXAMPLE));
}

#[test]
fn stale_document_mismatched_url_and_midflight_disable_reject_captures_silently() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    let finished = phone.finish(view, EXAMPLE);
    let (ticket, _) = capture_tickets(&finished).pop().unwrap();

    phone.send(Input::SetCaptureEnabled(false));
    phone.send(Input::Captured {
        ticket,
        raw_json: capture_json(EXAMPLE, "Example", "Disabled mid-flight", None, false),
    });
    let page = phone.showing().page.as_ref().unwrap().id;
    assert!(phone.views.browser.captures(page).unwrap().is_empty());

    let on = phone.send(Input::SetCaptureEnabled(true));
    let (ticket2, _) = capture_tickets(&on).pop().unwrap();
    phone.send(Input::Captured {
        ticket: ticket2,
        raw_json: capture_json(BONSAI, "Wrong", "Mismatched URL payload", None, false),
    });
    assert!(phone.views.browser.captures(page).unwrap().is_empty());

    let reload = phone.send(Input::ViewAct {
        view,
        act: ViewAct::Reload,
    });
    assert!(!reload.engine.is_empty());
    phone.ack();
    phone.start(view, EXAMPLE);
    phone.history_changed(view);
    let finished2 = phone.finish(view, EXAMPLE);
    let (stale_ticket, _) = capture_tickets(&finished2).pop().unwrap();

    phone.send(Input::Address {
        text: BONSAI.into(),
        scope: AddressScope::ThisTree,
    });
    phone.ack();
    phone.start(view, BONSAI);
    phone.history_push(view, BONSAI);
    phone.send(Input::Captured {
        ticket: stale_ticket,
        raw_json: capture_json(EXAMPLE, "Example", "Stale document body", None, false),
    });
    assert!(phone.views.browser.captures(page).unwrap().is_empty());
}

#[test]
fn remember_selection_works_while_auto_capture_off_and_emits_notices() {
    let mut phone = Phone::new();
    phone.send(Input::SetCaptureEnabled(false));
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    phone.finish(view, EXAMPLE);
    let doc = phone.showing().document.unwrap();
    let rev_before = phone.frame.as_ref().unwrap().revision;

    let blocked = phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(EXAMPLE, "Example", "", None, true),
    });
    assert_eq!(
        blocked.chrome,
        vec![ChromeEffect::Notice(
            "Form fields and pages with a password are never remembered.".into()
        )]
    );

    let empty = phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(EXAMPLE, "Example", "   ", None, false),
    });
    assert_eq!(
        empty.chrome,
        vec![ChromeEffect::Notice(
            "Select the text of the post or article to remember.".into()
        )]
    );

    let wrong_url = phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(BONSAI, "Wrong", "Selected text", None, false),
    });
    assert!(wrong_url.chrome.is_empty());

    let saved = phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(
            EXAMPLE,
            "Example",
            "Memorable quoted passage",
            Some("https://example.org/#quote-1"),
            false,
        ),
    });
    assert_eq!(
        saved.chrome,
        vec![ChromeEffect::Notice("Selection saved.".into())]
    );
    let frame = saved.frame.expect("has_saved_text flips true");
    assert_eq!(frame.revision, rev_before);
    assert!(frame.showing.unwrap().has_saved_text);

    let stale_doc = DocumentKey {
        generation: doc.generation + 99,
        ..doc
    };
    let stale = phone.send(Input::RememberSelection {
        document: stale_doc,
        raw_json: capture_json(EXAMPLE, "Example", "Ignored stale selection", None, false),
    });
    assert!(stale.chrome.is_empty());
}

#[test]
fn omnibox_returns_fts5_saved_text_hits_and_opens_reader_without_navigating() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    let finished = phone.finish(view, EXAMPLE);
    let (ticket, _) = capture_tickets(&finished).pop().unwrap();
    phone.send(Input::Captured {
        ticket,
        raw_json: capture_json(
            EXAMPLE,
            "Field Guide",
            "Sequoia conifers thrive along coastal fog belts.",
            None,
            false,
        ),
    });
    let doc = phone.showing().document.unwrap();
    phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(
            EXAMPLE,
            "Field Guide",
            "Coastal sequoia roots interlock underground.",
            Some("https://example.org/#roots"),
            false,
        ),
    });

    let page = phone.showing().page.as_ref().unwrap().id;
    let captures = phone.views.browser.captures(page).unwrap();
    assert_eq!(captures.len(), 2);

    let now_ms = 1_775_000_000_000;
    let omni = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: "sequoia".into(),
                scope: AddressScope::ThisTree,
            },
            now_ms,
        )
        .unwrap();

    assert!(
        matches!(omni.default_pick, Some(OmniboxPick::Navigate { .. })),
        "existing Return default precedence must stay web search when no forest/bookmark matches: {:?}",
        omni.default_pick
    );
    let saved_section = omni
        .sections
        .iter()
        .find(|s| s.group == OmniboxGroup::SavedText)
        .expect("Saved text section present");
    assert_eq!(saved_section.heading, "Saved text");
    assert_eq!(saved_section.rows.len(), 2);
    assert!(saved_section
        .rows
        .iter()
        .all(|row| row.icon == OmniboxIcon::Saved));
    assert!(saved_section
        .rows
        .iter()
        .all(|row| row.subtitle.as_deref().is_some_and(|s| s.contains("at "))));

    let pick = saved_section.rows[0].pick.clone();
    let expected_capture = match &pick {
        OmniboxPick::SavedText {
            page: hit_page,
            capture,
        } => {
            assert_eq!(*hit_page, page);
            *capture
        }
        other => panic!("expected SavedText pick, got {other:?}"),
    };
    let picked = phone.send(Input::Pick(pick));
    assert!(
        picked.engine.is_empty(),
        "picking Saved text must not navigate"
    );
    assert_eq!(
        picked.chrome,
        vec![ChromeEffect::SavedText {
            page,
            capture: Some(expected_capture),
        }]
    );
}

#[test]
fn saved_text_view_orders_newest_first_defaults_to_page_and_rejects_missing_capture() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    let finished = phone.finish(view, EXAMPLE);
    let (ticket, _) = capture_tickets(&finished).pop().unwrap();
    let page = phone.showing().page.as_ref().unwrap().id;
    let doc = phone.showing().document.unwrap();

    phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(EXAMPLE, "Guide", "First selection", None, false),
    });
    let only_selection = phone.views.saved_text(page, None).unwrap().unwrap();
    assert_eq!(only_selection.selected.kind, CaptureKind::Selection);
    assert_eq!(only_selection.selected.text, "First selection");

    phone.send(Input::Captured {
        ticket,
        raw_json: capture_json(EXAMPLE, "Guide", "Full page text", None, false),
    });
    phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(
            EXAMPLE,
            "Guide",
            "Newer selection",
            Some("https://example.org/#part-2"),
            false,
        ),
    });

    let default_view = phone.views.saved_text(page, None).unwrap().unwrap();
    assert_eq!(default_view.items.len(), 3);
    assert!(default_view.items[0].id > default_view.items[1].id);
    assert!(default_view.items[1].id > default_view.items[2].id);
    assert_eq!(
        default_view.selected.kind,
        CaptureKind::Page,
        "default selection prefers newest Page over newer Selection"
    );
    assert_eq!(default_view.selected.text, "Full page text");

    let newest_selection_id = default_view.items[0].id;
    let explicit = phone
        .views
        .saved_text(page, Some(newest_selection_id))
        .unwrap()
        .unwrap();
    assert_eq!(explicit.selected.id, newest_selection_id);
    assert_eq!(explicit.selected.text, "Newer selection");
    assert_eq!(
        explicit.selected.citation_url,
        Some(url("https://example.org/#part-2"))
    );

    assert!(
        phone
            .views
            .saved_text(page, Some(CaptureId(999_999)))
            .unwrap()
            .is_none(),
        "missing capture must return None rather than substituting"
    );
}

#[test]
fn open_saved_live_reopens_visit_and_loads_citation_permalink() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    let finished = phone.finish(view, EXAMPLE);
    let (ticket, _) = capture_tickets(&finished).pop().unwrap();
    let page = phone.showing().page.as_ref().unwrap().id;
    let doc = phone.showing().document.unwrap();
    let tree = phone.showing().tree.as_ref().unwrap().id;

    phone.send(Input::Captured {
        ticket,
        raw_json: capture_json(EXAMPLE, "Example", "Main article text", None, false),
    });
    phone.send(Input::RememberSelection {
        document: doc,
        raw_json: capture_json(
            EXAMPLE,
            "Example",
            "Cited comment",
            Some("https://example.org/#comment-7"),
            false,
        ),
    });
    let view_data = phone.views.saved_text(page, None).unwrap().unwrap();
    let page_capture = view_data
        .items
        .iter()
        .find(|i| i.kind == CaptureKind::Page)
        .unwrap()
        .id;
    let cited_capture = view_data
        .items
        .iter()
        .find(|i| i.kind == CaptureKind::Selection)
        .unwrap()
        .id;

    phone.send(Input::TreeAct {
        tree,
        act: TreeAct::Shelve,
    });
    assert!(phone.frame.as_ref().unwrap().showing.is_none());

    let reopened = phone.send(Input::OpenSavedLive(page_capture));
    assert!(reopened.chrome.contains(&ChromeEffect::EnterPage));
    assert!(reopened.engine.iter().any(|effect| matches!(
        effect,
        EngineEffect::Issue {
            operation: Operation::LoadUrl(u),
            ..
        } if u.as_str() == EXAMPLE
    )));
    phone.ack();
    let active_view = phone.shown.unwrap();
    phone.start(active_view, EXAMPLE);
    phone.history_push(active_view, EXAMPLE);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, page);

    let cited = phone.send(Input::OpenSavedLive(cited_capture));
    assert!(cited.chrome.contains(&ChromeEffect::EnterPage));
    assert!(cited.engine.iter().any(|effect| matches!(
        effect,
        EngineEffect::Issue {
            operation: Operation::LoadUrl(u),
            ..
        } if u.as_str() == "https://example.org/#comment-7"
    )));
}
