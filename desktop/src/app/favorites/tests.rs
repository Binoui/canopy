use super::*;
use std::fs;

fn saved(home: &str) -> Pin {
    Pin::Site(Site::new(home.parse().unwrap(), "Work".into(), None))
}

fn open(tree: &mut Tree, address: &str) -> Result<TreeId> {
    let url = web_url(address)?;
    tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
    tree.commit(true, url)?;
    let forest = tree.forest()?;
    Ok(forest.tree_of(forest.current().unwrap()).unwrap())
}

#[test]
fn exact_addresses_keep_their_order_across_restarts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let first = saved("https://example.test/work?q=1#one");
    let second = saved("https://example.test/work?q=1#two");
    let third = saved("https://example.test/work?q=2#one");
    let mut list = Pins::load(dir.path());
    for item in [&first, &second, &third, &first] {
        list.edit(dir.path(), PinEdit::Add(item.clone()))?;
    }
    list.edit(dir.path(), list.movement(&second.key(), -1).unwrap())?;
    list.edit(dir.path(), list.movement(&first.key(), 1).unwrap())?;
    let mut list = Pins::load(dir.path());
    assert_eq!(list.items(), [second.clone(), third.clone(), first.clone()]);
    for item in [first, second, third] {
        list.edit(dir.path(), PinEdit::Remove(item.key()))?;
    }
    assert!(Pins::load(dir.path()).items().is_empty());
    assert!(!dir.path().join(FILE).exists());
    Ok(())
}

#[test]
fn invalid_profiles_are_preserved_on_first_edit() -> Result<()> {
    for data in [
        "[",
        r#"[{"home":"file:///tmp/secret","title":"File"}]"#,
        r#"[{"home":"https://me:password@example.test","title":"Private"}]"#,
        r#"[{"home":"https://a.test","title":"A"},{"home":"https://a.test/","title":"B"}]"#,
        r#"[{"home":"https://a.test","title":"A","future":"keep"}]"#,
        r#"[{"Tree":"missing-id"}]"#,
        r#"[{"Workspace":"00000000000000000000000001"}]"#,
    ] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(FILE);
        fs::write(&path, data)?;
        let mut list = Pins::load(dir.path());
        assert!(list.items().is_empty());
        assert_eq!(fs::read_to_string(&path)?, data);
        list.edit(dir.path(), PinEdit::Add(saved("https://a.test/")))?;
        list.edit(dir.path(), PinEdit::Add(saved("https://b.test/")))?;
        let backups = fs::read_dir(dir.path())?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|e| e.path() != path)
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(backups[0].path())?, data);
        assert_eq!(Pins::load(dir.path()).items().len(), 2);
    }
    Ok(())
}

#[test]
fn a_failed_write_leaves_the_strip_unchanged() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut list = Pins::load(dir.path());
    let item = saved("https://example.test/");
    list.edit(dir.path(), PinEdit::Add(item.clone()))?;
    assert!(
        list.edit(&dir.path().join(FILE), PinEdit::Remove(item.key()))
            .is_err()
    );
    assert_eq!(list.items(), [item]);
    Ok(())
}

#[test]
fn an_unreadable_list_defers_tree_import_until_an_explicit_edit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(FILE);
    let unknown = r#"[{"type":"future"}]"#;
    fs::write(&path, unknown)?;
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let id = open(&mut tree, "https://a.test/")?;
    tree.browser.place_tree(id, Move::Pin(true))?;
    let mut forest = tree.forest()?;
    let mut pins = Pins::load(dir.path());
    assert!(
        pins.migrate_trees(dir.path(), &mut tree, &mut forest)
            .is_err()
    );
    assert_eq!(fs::read_to_string(&path)?, unknown);
    assert!(tree.forest()?.tree(id).unwrap().place.pinned());
    let site = saved("https://b.test/");
    pins.edit(dir.path(), PinEdit::Add(site.clone()))?;
    pins.migrate_trees(dir.path(), &mut tree, &mut forest)?;
    assert_eq!(
        Pins::load(dir.path()).items(),
        [site, Pin::Scope(PinScope::Tree(id))]
    );
    assert!(!forest.tree(id).unwrap().place.pinned());
    assert!(
        fs::read_dir(dir.path())?
            .flatten()
            .any(|e| fs::read_to_string(e.path()).is_ok_and(|s| s == unknown))
    );
    Ok(())
}

#[test]
fn legacy_sites_and_tree_pins_survive_migration_reorder_and_close() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("forest.sqlite3");
    let mut tree = Tree::open(&path)?;
    let a = open(&mut tree, "https://a.test/")?;
    let b = open(&mut tree, "https://b.test/")?;
    for id in [b, a] {
        tree.browser.place_tree(id, Move::Pin(true))?;
    }
    let site = serde_json::json!({"home":"https://a.test/work?q=1#one","title":"Work","anchor":a.root(),"icon":{"width":1,"height":1,"bgra":"AQID/w=="}});
    fs::write(dir.path().join(FILE), serde_json::to_vec(&[&site])?)?;
    let mut forest = tree.forest()?;
    let mut pins = Pins::load(dir.path());
    pins.migrate_trees(dir.path(), &mut tree, &mut forest)?;
    assert!(!forest.tabs().iter().any(|t| t.place.pinned()));
    assert_eq!(serde_json::to_value(&pins.items()[0])?, site);
    let ta = Pin::Scope(PinScope::Tree(a));
    let tb = Pin::Scope(PinScope::Tree(b));
    assert_eq!(&pins.items()[1..], [tb.clone(), ta.clone()]);
    tree.browser.place_tree(a, Move::Pin(true))?;
    forest = tree.forest()?;
    pins.migrate_trees(dir.path(), &mut tree, &mut forest)?;
    let session = Pin::Scope(PinScope::Session(SessionId::fresh()));
    pins.edit(dir.path(), PinEdit::Add(session.clone()))?;
    let first = pins.items()[0].clone();
    pins.edit(dir.path(), PinEdit::Move(session.key(), first.key()))?;
    tree.change(&tree.forest()?, Change::Close(a))?;
    drop(tree);
    let mut tree = Tree::open(&path)?;
    let mut forest = tree.forest()?;
    let mut pins = Pins::load(dir.path());
    pins.migrate_trees(dir.path(), &mut tree, &mut forest)?;
    assert_eq!(pins.items(), [session, first, tb, ta]);
    assert!(!forest.tree(a).unwrap().place.is_tab());
    assert_eq!(
        PinScope::Tree(a)
            .destination(&tree.browser, &forest, &Layout::default(), |t| t.last_visit)?,
        Some(a.root())
    );
    Ok(())
}

#[test]
fn site_resumes_the_last_view_on_its_host_then_reuses_the_exact_saved_address() -> Result<()> {
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let home = "https://www.youtube.test/feed?q=1#top";
    let linked = open(&mut tree, home)?;
    let site = Site::new(web_url(home)?, "Team projects".into(), Some(linked.root()));
    let pin = Pin::Site(site.clone());
    let layout = Layout::default();
    tree.commit(false, web_url("https://youtube.test/video")?)?;
    let video = tree.current().unwrap().visit;
    tree.commit(false, web_url("https://youtube.test/later")?)?;
    let url = tree.act(Act::Select(video))?.unwrap();
    tree.commit(true, url)?;
    tree.commit(false, web_url("https://reddit.test/thread")?)?;
    let reddit = tree.current().unwrap().visit;
    let other = open(&mut tree, "https://youtube.test/unrelated")?;
    let forest = tree.forest()?;
    assert_eq!(forest.tree_of(reddit), Some(linked));
    assert_eq!(forest.visit(reddit).unwrap().parent, Some(video));
    assert!(!pin.active(forest.visit(other.root()), &forest, &layout));
    assert!(!pin.active(forest.visit(reddit), &forest, &layout));
    assert!(pin.active(forest.visit(video), &forest, &layout));
    assert!(Pin::Scope(PinScope::Tree(linked)).active(forest.visit(video), &forest, &layout));
    assert!(
        matches!(site.destination(false, &tree.browser, &forest, None)?, Some(Act::Select(id)) if id == video)
    );
    assert!(
        matches!(site.destination(true, &tree.browser, &forest, None)?, Some(Act::Select(id)) if id == linked.root())
    );
    assert_eq!(
        PinScope::Tree(linked).destination(&tree.browser, &forest, &layout, |t| t.last_visit)?,
        Some(reddit)
    );
    tree.change(&forest, Change::Close(linked))?;
    let closed = tree.forest()?;
    assert!(
        matches!(site.destination(false, &tree.browser, &closed, None)?, Some(Act::Go(url, NavigationTarget::Root)) if url == site.home)
    );
    assert_eq!(closed.visit(reddit).unwrap().parent, Some(video));
    tree.change(&closed, Change::Undo)?;
    assert!(
        matches!(site.destination(false, &tree.browser, &tree.forest()?, None)?, Some(Act::Select(id)) if id == video)
    );
    assert!(tree.forest()?.tree(linked).unwrap().place.is_tab());
    Ok(())
}

#[test]
fn closing_the_linked_tree_starts_a_fresh_site_and_binds_only_after_commit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let home = "https://a.test/team?q=1#notes";
    let original = open(&mut tree, home)?;
    tree.commit(false, web_url("https://a.test/later")?)?;
    let later = tree.current().unwrap().visit;
    let other = open(&mut tree, home)?;
    let site = Site::new(web_url(home)?, "Team".into(), Some(original.root()));
    let mut pins = Pins::default();
    pins.edit(dir.path(), PinEdit::Add(Pin::Site(site.clone())))?;
    tree.change(&tree.forest()?, Change::Close(original))?;
    let closed = tree.forest()?;
    let act = site
        .destination(true, &tree.browser, &closed, None)?
        .unwrap();
    assert!(matches!(&act, Act::Go(url, NavigationTarget::Root) if url == &site.home));
    let (url, target) = tree.request(act, &[])?.unwrap();
    let mut load = Load::new(1, url.clone(), target);
    load.bind_favorite = true;
    assert_eq!(Pins::load(dir.path()).items(), [Pin::Site(site.clone())]);
    tree.commit(true, url)?;
    let forest = tree.forest()?;
    let fresh = forest.current().unwrap();
    assert_ne!(fresh, original.root());
    assert_ne!(fresh, other.root());
    assert_eq!(forest.visit(fresh).unwrap().parent, None);
    assert_eq!(forest.visit(later).unwrap().parent, Some(original.root()));
    assert!(!forest.tree(original).unwrap().place.is_tab());
    pins.edit(dir.path(), load.favorite_binding(&forest).unwrap())?;
    let pins = Pins::load(dir.path());
    let Pin::Site(rebound) = &pins.items()[0] else {
        panic!()
    };
    assert_eq!(rebound.anchor, Some(fresh));
    assert_eq!(rebound.home, site.home);
    assert!(
        matches!(rebound.destination(false, &tree.browser, &forest, None)?, Some(Act::Select(id)) if id == fresh)
    );
    Ok(())
}

#[test]
fn stale_links_open_once_and_redirects_keep_the_saved_address() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let site = Site::new(
        web_url("https://example.test/login?q=1#form")?,
        "Work".into(),
        Some("00000000000000000000000001".parse()?),
    );
    let mut list = Pins::default();
    list.edit(dir.path(), PinEdit::Add(Pin::Site(site.clone())))?;
    let forest = tree.forest()?;
    let act = site
        .destination(false, &tree.browser, &forest, None)?
        .unwrap();
    let (url, target) = tree.request(act, &[])?.unwrap();
    assert_eq!(url, site.home);
    let mut load = Load::new(1, url, target);
    load.bind_favorite = true;
    assert!(
        site.destination(false, &tree.browser, &forest, Some(&load))?
            .is_none()
    );
    tree.failed();
    assert_eq!(Pins::load(dir.path()).items(), [Pin::Site(site.clone())]);
    let act = site
        .destination(false, &tree.browser, &forest, None)?
        .unwrap();
    let (url, target) = tree.request(act, &[])?.unwrap();
    let mut retry = Load::new(2, url, target);
    retry.bind_favorite = true;
    tree.commit(true, web_url("https://example.test/dashboard")?)?;
    let visit = tree.current().unwrap().visit;
    let committed = tree.forest()?;
    let unrelated = Load::new(3, site.home.clone(), target);
    assert!(unrelated.favorite_binding(&committed).is_none());
    list.edit(dir.path(), retry.favorite_binding(&committed).unwrap())?;
    let list = Pins::load(dir.path());
    let Pin::Site(rebound) = &list.items()[0] else {
        panic!()
    };
    assert_eq!(rebound.home, site.home);
    assert_eq!(rebound.anchor, Some(visit));
    assert!(
        matches!(rebound.destination(true, &tree.browser, &committed, None)?, Some(Act::Go(url, NavigationTarget::Branch(id))) if url == site.home && id.root() == visit)
    );
    Ok(())
}

#[test]
fn grouping_replaces_one_tile_and_session_resume_tracks_membership() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let a = open(&mut tree, "https://a.test/")?;
    let b = open(&mut tree, "https://b.test/")?;
    tree.commit(false, web_url("https://b.test/child")?)?;
    let child = tree.current().unwrap().visit;
    let c = open(&mut tree, "https://c.test/")?;
    let forest = tree.forest()?;
    let mut layout = Layout::default();
    layout.reconcile(&forest);
    let mut pins = Pins::default();
    let first = saved("https://example.test/");
    pins.edit(dir.path(), PinEdit::Add(first.clone()))?;
    pins.edit(dir.path(), PinEdit::Add(Pin::Scope(PinScope::Tree(a))))?;
    assert_eq!(
        pins.entries(&forest, &layout, Some(c), None),
        [Entry::Tree(b), Entry::Tree(c)]
    );
    let mut next = layout.clone();
    let changed = pins.group(&forest, &mut next, b, a).unwrap();
    assert!(layout.group(a).is_none());
    layout.update_sessions(&mut tree.browser, &next)?;
    pins.save(dir.path(), changed)?;
    let session = PinScope::Session(next.group(a).unwrap().id);
    assert_eq!(Pins::load(dir.path()).items(), [first, Pin::Scope(session)]);
    assert_eq!(
        pins.entries(&forest, &next, Some(c), None),
        [Entry::Tree(c)]
    );
    assert_eq!(
        pins.entries(&forest, &next, Some(a), None),
        [Entry::Tree(a), Entry::Tree(b), Entry::Tree(c)]
    );
    assert_eq!(tree.forest()?.current(), Some(c.root()));
    assert_eq!(tree.forest()?.visit(child).unwrap().parent, Some(b.root()));
    assert_eq!(
        session.destination(&tree.browser, &forest, &next, |t| t.last_visit)?,
        Some(child)
    );
    pins.edit(dir.path(), PinEdit::Add(Pin::Scope(PinScope::Tree(a))))?;
    assert_eq!(
        pins.entries(&forest, &next, Some(a), None),
        [Entry::Tree(a), Entry::Tree(b), Entry::Tree(c)]
    );
    assert_eq!(
        pins.entries(&forest, &next, Some(c), None),
        [Entry::Tree(c)]
    );
    pins.edit(dir.path(), PinEdit::Remove(Pin::Scope(PinScope::Tree(a))))?;
    assert!(pins.group(&forest, &mut next, c, a).is_none());
    next.move_to(c, Some(a));
    assert_eq!(
        session.destination(&tree.browser, &forest, &next, |t| t.last_visit)?,
        Some(c.root())
    );
    next.move_to(c, None);
    next.rename(a, "Project".into());
    assert_eq!(session.title(&forest, &next), Some("Project"));
    assert_eq!(
        session.destination(&tree.browser, &forest, &next, |t| t.last_visit)?,
        Some(child)
    );
    assert_eq!(
        pins.after_layout(&next, &layout).unwrap(),
        [saved("https://example.test/")]
    );
    assert_eq!(
        session.destination(&tree.browser, &forest, &layout, |t| t.last_visit)?,
        None
    );
    Ok(())
}

#[test]
fn the_last_session_member_survives_closure_and_restart_without_opening_its_siblings() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("forest.sqlite3");
    let mut tree = Tree::open(&path)?;
    let older = open(&mut tree, "https://older.test/")?;
    let recent = open(&mut tree, "https://recent.test/")?;
    tree.commit(false, web_url("https://recent.test/child")?)?;
    let child = tree.current().unwrap().visit;
    let outside = open(&mut tree, "https://other.test/")?;
    let mut layout = Layout::default();
    let forest = tree.forest()?;
    layout.reconcile(&forest);
    layout.create(&[older, recent], "Project".into());
    let session = PinScope::Session(layout.group(recent).unwrap().id);
    let main = |t: &TreeSummary| t.id.root();
    for scope in [PinScope::Tree(recent), session] {
        assert_eq!(
            scope.destination(&tree.browser, &forest, &layout, main)?,
            Some(recent.root())
        );
    }
    assert_eq!(
        session.preview_pages(&forest, &layout, main),
        [older.root(), recent.root()]
    );
    tree.change(&forest, Change::Close(recent))?;
    assert_eq!(
        session.destination(&tree.browser, &tree.forest()?, &layout, main)?,
        Some(child)
    );
    tree.change(&tree.forest()?, Change::Close(older))?;
    drop(tree);
    let mut tree = Tree::open(&path)?;
    let forest = tree.forest()?;
    layout.reconcile(&forest);
    let visit = session
        .destination(&tree.browser, &forest, &layout, main)?
        .unwrap();
    assert_eq!(visit, child);
    assert_eq!(forest.current(), Some(outside.root()));
    assert_eq!(forest.tabs().len(), 1);
    let url = tree.act(Act::Select(visit))?.unwrap();
    tree.commit(true, url)?;
    let forest = tree.forest()?;
    assert_eq!(forest.current(), Some(child));
    assert!(forest.tree(recent).unwrap().place.is_tab());
    assert!(!forest.tree(older).unwrap().place.is_tab());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn a_remote_member_neither_claims_a_site_nor_blocks_session_resume() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("forest.sqlite3");
    let mut tree = Tree::open(&path)?;
    let local = open(&mut tree, "https://local.test/")?;
    let remote = open(&mut tree, "https://remote.test/")?;
    open(&mut tree, "https://other.test/")?;
    let mut layout = Layout::default();
    layout.reconcile(&tree.forest()?);
    let mut pins = Pins::default();
    pins.edit(dir.path(), PinEdit::Add(Pin::Scope(PinScope::Tree(remote))))?;
    let mut standalone = layout.clone();
    assert!(pins.can_group(&tree.forest()?, &standalone, local, remote));
    layout.create(&[local, remote], "Project".into());
    let session = PinScope::Session(layout.group(remote).unwrap().id);
    rusqlite::Connection::open(&path)?.execute(
        "UPDATE tree_state SET holder='00000000000000000000000001', place='elsewhere', position=NULL WHERE root_id=?1",
        [remote.root().to_string()],
    )?;
    let forest = tree.forest()?;
    assert!(!pins.can_group(&forest, &standalone, local, remote));
    assert!(
        pins.group(&forest, &mut standalone, local, remote)
            .is_none()
    );
    assert!(standalone.sessions().is_empty());
    let site = Site::new(
        web_url("https://remote.test/")?,
        "Remote".into(),
        Some(remote.root()),
    );
    for saved in [true, false] {
        assert!(
            matches!(site.destination(saved, &tree.browser, &forest, None)?, Some(Act::Go(url, NavigationTarget::Root)) if url == site.home)
        );
    }
    assert_eq!(
        session.destination(&tree.browser, &forest, &layout, |t| t.last_visit)?,
        Some(local.root())
    );
    assert!(
        forest
            .tree(remote)
            .unwrap()
            .place
            .open_elsewhere()
            .is_some()
    );
    Ok(())
}

#[test]
fn previews_leave_out_waiting_and_dismissed_links() -> Result<()> {
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let root = open(&mut tree, "https://a.test/")?;
    let dismissed = tree.queue(web_url("https://a.test/dismissed")?)?.unwrap();
    tree.browser.dismiss(dismissed)?;
    let waiting = tree.queue(web_url("https://a.test/waiting")?)?.unwrap();
    tree.commit(false, web_url("https://a.test/child")?)?;
    let child = tree.current().unwrap().visit;
    let forest = tree.forest()?;
    assert!(forest.visit(dismissed).unwrap().dismissed_at.is_some());
    assert!(forest.is_waiting(waiting));
    let scope = PinScope::Tree(root);
    assert_eq!(
        scope.preview_pages(&forest, &Layout::default(), |t| t.last_visit),
        [root.root(), child]
    );
    Ok(())
}

#[test]
fn grouping_needs_two_open_standalone_trees_and_keeps_a_separate_source_pin() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let target = open(&mut tree, "https://target.test/")?;
    let source = open(&mut tree, "https://source.test/")?;
    let outside = open(&mut tree, "https://outside.test/")?;
    let forest = tree.forest()?;
    let mut layout = Layout::default();
    layout.reconcile(&forest);
    let mut pins = Pins::default();
    let source_pin = Pin::Scope(PinScope::Tree(source));
    pins.edit(dir.path(), PinEdit::Add(source_pin.clone()))?;
    assert!(!pins.can_group(&forest, &layout, source, target));
    pins.edit(dir.path(), PinEdit::Add(Pin::Scope(PinScope::Tree(target))))?;
    assert!(!pins.can_group(&forest, &layout, target, target));
    assert!(!pins.can_group(&forest, &Layout::default(), source, target));
    assert!(pins.can_group(&forest, &layout, source, target));
    for id in [target, source] {
        tree.change(&tree.forest()?, Change::Close(id))?;
        let closed = tree.forest()?;
        assert!(!pins.can_group(&closed, &layout, source, target));
        assert!(pins.group(&closed, &mut layout, source, target).is_none());
        assert!(layout.sessions().is_empty());
        tree.change(&closed, Change::Undo)?;
    }
    let forest = tree.forest()?;
    let changed = pins.group(&forest, &mut layout, source, target).unwrap();
    let session = PinScope::Session(layout.group(target).unwrap().id);
    assert_eq!(changed, [source_pin.clone(), Pin::Scope(session)]);
    assert!(!pins.can_group(&forest, &layout, outside, target));
    assert!(!pins.can_group(&forest, &layout, source, target));
    assert_eq!(
        pins.entries(&forest, &layout, Some(outside), None),
        [Entry::Tree(outside)]
    );
    assert!(
        matches!(pins.entries(&forest, &layout, Some(source), None).first(), Some(Entry::Group(g)) if g.trees.contains(&source))
    );
    assert!(
        matches!(pins.entries(&forest, &layout, Some(outside), Some(source)).first(), Some(Entry::Group(g)) if g.trees.contains(&source))
    );
    pins.save(dir.path(), changed)?;
    assert_eq!(
        Pins::load(dir.path()).items(),
        [source_pin, Pin::Scope(session)]
    );
    assert_eq!(
        pins.entries(&forest, &layout, Some(source), None),
        [
            Entry::Tree(target),
            Entry::Tree(source),
            Entry::Tree(outside)
        ]
    );
    Ok(())
}
