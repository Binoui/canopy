use super::*;
use crate::app::{
    panes::Panes,
    tree::{Act, Change, Tree},
};
use anyhow::Result;
use canopy::browser::{Landing, NavigationTarget};
use url::Url;

fn start() -> Result<(Tree, TreeId, Url)> {
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let url = Url::parse("https://example.test/")?;
    tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
    tree.commit(true, url.clone())?;
    let session = tree.forest()?.tabs()[0].id;
    Ok((tree, session, url))
}

#[test]
fn a_fork_keeps_one_tab_and_background_links_keep_their_slots() -> Result<()> {
    let (mut tree, session, url) = start()?;
    let mut org = Organization::default();
    org.reconcile(&tree.forest()?);
    tree.commit(false, url.join("first")?)?;
    let first = tree.current().unwrap().visit;
    org.arrive(session, Some(session.root()), first);
    tree.queue(url.join("queued")?)?;
    let forest = tree.forest()?;
    let queued = forest.children(first)[0];
    org.reconcile(&forest);
    assert_eq!(org.column(session).rows, [first, queued]);
    let back = tree.act(Act::Back)?.unwrap();
    tree.commit(true, back)?;
    org.arrive(session, Some(first), session.root());
    tree.commit(false, url.join("second")?)?;
    let second = tree.current().unwrap().visit;
    org.arrive(session, Some(session.root()), second);
    let forest = tree.forest()?;
    assert_eq!(forest.children(session.root()).len(), 2);
    assert_eq!(forest.visit(queued).unwrap().parent, Some(first));
    assert!(!org.reconcile(&forest));
    assert_eq!(org.column(session).rows, [second, queued]);
    assert_eq!(org.column(session).next(Some(second)), Some(queued));
    assert_eq!(org.column(session).next(Some(queued)), Some(second));
    let profile = tempfile::tempdir()?;
    org.save(profile.path())?;
    let mut loaded = Organization::load(profile.path());
    assert!(!loaded.reconcile(&forest));
    assert_eq!(loaded.column(session).rows, [second, queued]);
    let target = tree.act(Act::Select(queued))?.unwrap();
    tree.commit(true, target)?;
    loaded.arrive(session, None, queued);
    assert!(
        tree.view
            .request(&mut tree.browser, &tree.audible, &loaded, Act::Back, &[])?
            .is_none()
    );
    tree.commit(false, url.join("third")?)?;
    let third = tree.current().unwrap().visit;
    loaded.arrive(session, Some(queued), third);
    assert_eq!(loaded.column(session).rows, [second, third]);
    Ok(())
}

#[test]
fn reorder_hide_and_undo_close_keep_history_intact() -> Result<()> {
    let (mut tree, session, url) = start()?;
    let root = session.root();
    tree.queue(url.join("one")?)?;
    tree.queue(url.join("two")?)?;
    let forest = tree.forest()?;
    let mut org = Organization::default();
    org.reconcile(&forest);
    let [_, one, two] = org.tabs(session) else {
        panic!("expected two queued links")
    };
    let (one, two) = (*one, *two);
    assert!(org.move_row(&forest, two, root, DropAt::Before));
    assert!(!org.move_row(&forest, one, one, DropAt::After));
    org.hide(one, Hide::Page);
    assert_eq!(org.column(session).rows, [two, root]);
    org.restore(session, one);
    assert_eq!(tree.forest()?, forest);
    let mut panes = Panes::default();
    assert_eq!(
        tree.change_with_panes(&forest, Change::ClosePage(two), &mut panes, &mut org)?,
        Landing::Unchanged
    );
    org.reconcile(&tree.forest()?);
    assert_eq!(org.column(session).rows, [root, one]);
    tree.change_with_panes(&tree.forest()?, Change::Undo, &mut panes, &mut org)?;
    org.reconcile(&tree.forest()?);
    assert_eq!(org.column(session).rows, [two, root, one]);
    assert_eq!(tree.forest()?.children(root).len(), 2);
    Ok(())
}

#[test]
fn last_tab_closes_the_session_even_with_many_visited_pages() -> Result<()> {
    let (mut tree, session, url) = start()?;
    tree.commit(false, url.join("child")?)?;
    tree.commit(false, url.join("last")?)?;
    let forest = tree.forest()?;
    let current = forest.current().unwrap();
    let mut org = Organization::default();
    org.reconcile(&forest);
    assert_eq!(org.column(session).rows, [current]);
    let mut panes = Panes::default();
    assert_eq!(
        tree.change_with_panes(&forest, Change::ClosePage(current), &mut panes, &mut org)?,
        Landing::Start
    );
    let closed = tree.forest()?;
    assert!(closed.tabs().is_empty());
    assert_eq!(closed.history()[0].page_count, 3);
    assert_eq!(
        tree.change_with_panes(&closed, Change::Undo, &mut panes, &mut org)?,
        Landing::Restore(current)
    );
    Ok(())
}

#[test]
fn moving_an_open_tab_leaves_its_queued_children_behind() -> Result<()> {
    let (mut tree, session, url) = start()?;
    let next = url.join("new")?;
    tree.act(Act::Go(next.clone(), NavigationTarget::Branch(session)))?;
    tree.commit(true, next)?;
    let page = tree.current().unwrap().visit;
    tree.queue(url.join("queued")?)?;
    let forest = tree.forest()?;
    let queued = forest.children(page)[0];
    let mut org = Organization::default();
    org.reconcile(&forest);
    assert_eq!(
        tree.change_with_panes(
            &forest,
            Change::MoveTab(page),
            &mut Panes::default(),
            &mut org
        )?,
        Landing::Restore(page)
    );
    let after = tree.forest()?;
    org.reconcile(&after);
    assert_eq!(after.tabs().len(), 2);
    assert_eq!(org.column(session).rows, [session.root(), queued]);
    assert_eq!(org.column(after.tabs()[1].id).rows, [page]);
    assert_eq!(after.visit(queued).unwrap().parent, Some(session.root()));
    Ok(())
}

#[test]
fn moving_the_only_tab_starts_fresh_and_keeps_the_old_session_in_history() -> Result<()> {
    let (mut tree, session, url) = start()?;
    let last = url.join("last")?;
    tree.commit(false, last.clone())?;
    let forest = tree.forest()?;
    let mut org = Organization::default();
    org.reconcile(&forest);
    let source = forest.current().unwrap();
    let landing = tree.change_with_panes(
        &forest,
        Change::MoveTab(source),
        &mut Panes::default(),
        &mut org,
    )?;
    let after = tree.forest()?;
    assert_eq!(after.history()[0].id, session);
    assert_eq!(after.history()[0].page_count, 2);
    assert_eq!(after.tabs().len(), 1);
    let new = after.tabs()[0].id.root();
    assert_eq!(landing, Landing::Restore(new));
    assert_ne!(source, new);
    assert_eq!(after.visit(new).unwrap().url, last);
    Ok(())
}

#[test]
fn moving_a_waiting_link_leaves_its_opener_in_place() -> Result<()> {
    let (mut tree, session, url) = start()?;
    let link = url.join("link")?;
    tree.queue(link.clone())?;
    let forest = tree.forest()?;
    let mut org = Organization::default();
    org.reconcile(&forest);
    let queued = forest.children(session.root())[0];
    let landing = tree.change_with_panes(
        &forest,
        Change::MoveTab(queued),
        &mut Panes::default(),
        &mut org,
    )?;
    let after = tree.forest()?;
    org.reconcile(&after);
    let new = after.tabs()[1].id.root();
    assert_eq!(landing, Landing::Restore(new));
    assert_eq!(after.visit(new).unwrap().url, link);
    assert_eq!(org.column(session).rows, [session.root()]);
    Ok(())
}

#[test]
fn existing_profiles_keep_labels_pins_and_closed_pages() -> Result<()> {
    let (mut tree, session, url) = start()?;
    let root = session.root();
    tree.change(&tree.forest()?, Change::PinPage(root))?;
    tree.commit(false, url.join("child")?)?;
    let child = tree.current().unwrap().visit;
    tree.commit(false, url.join("leaf")?)?;
    let leaf = tree.current().unwrap().visit;
    let profile = tempfile::tempdir()?;
    let dir = profile.path();
    let old = serde_json::json!({
        "folded":[root], "closed":[child], "labels":{(root.to_string()):"Home"},
        "positions":{(leaf.to_string()):{"parent":null, "index":0}}
    });
    fs::write(dir.join(FILE), old.to_string())?;
    let mut org = Organization::load(dir);
    org.reconcile(&tree.forest()?);
    assert_eq!(org.label(root), Some("Home"));
    assert_eq!(org.column(session).rows, [leaf, root]);
    assert!(org.closed.contains(&child));
    Ok(())
}

#[test]
fn legacy_hidden_branches_turn_into_individually_restorable_tabs() -> Result<()> {
    let (mut tree, session, url) = start()?;
    let root = session.root();
    tree.queue(url.join("queued")?)?;
    let queued = tree.forest()?.children(root)[0];
    let other = url.join("independent")?;
    tree.act(Act::Go(other.clone(), NavigationTarget::Branch(session)))?;
    tree.commit(true, other)?;
    let other = tree.current().unwrap().visit;
    let mut org = Organization::default();
    org.hide(root, Hide::Branch);
    org.reconcile(&tree.forest()?);
    assert_eq!(org.column(session).rows, [other]);
    org.restore(session, queued);
    assert_eq!(org.column(session).rows, [queued, other]);
    Ok(())
}

#[test]
fn invalid_sidebar_files_are_preserved_before_recovery() -> Result<()> {
    for bytes in ["{", r#"{"future":true}"#] {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        fs::write(dir.join(FILE), bytes)?;
        let mut org = Organization::load(dir);
        let (tree, _, _) = start()?;
        org.reconcile(&tree.forest()?);
        org.save(dir)?;
        org.save(dir)?;
        let files = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        assert_eq!(files.len(), 2);
        let backup = files.iter().find(|f| f.file_name() != FILE).unwrap();
        assert_eq!(fs::read_to_string(backup.path())?, bytes);
    }
    Ok(())
}

#[test]
fn moving_a_branch_keeps_queued_and_hidden_tabs_without_opening_them() -> Result<()> {
    let (mut tree, destination, url) = start()?;
    let source_url = url.join("source")?;
    tree.act(Act::Go(source_url.clone(), NavigationTarget::Root))?;
    tree.commit(true, source_url)?;
    let source = tree.forest()?.tabs()[1].id;
    let branch = url.join("branch")?;
    tree.act(Act::Go(branch.clone(), NavigationTarget::Branch(source)))?;
    tree.commit(true, branch)?;
    let head = tree.current().unwrap().visit;
    tree.queue(url.join("queued")?)?;
    tree.queue(url.join("hidden")?)?;
    let before = tree.forest()?;
    let [queued, hidden] = before.children(head) else {
        panic!("expected two links")
    };
    let mut sidebar = Organization::default();
    sidebar.reconcile(&before);
    sidebar.rename(head, "Reading");
    sidebar.hide(*hidden, Hide::Page);

    let action = Change::MoveBranch {
        head,
        to: destination,
    };
    assert_eq!(
        tree.change_with_panes(&before, action, &mut Panes::default(), &mut sidebar)?,
        Landing::Unchanged
    );
    let after = tree.forest()?;
    assert!(sidebar.reconcile(&after));
    assert_eq!(after.current(), Some(head));
    assert_eq!(after.visit(head).unwrap().parent, Some(destination.root()));
    assert_eq!(sidebar.tabs(source), [source.root()]);
    assert_eq!(
        sidebar.column(destination).rows,
        [destination.root(), head, *queued]
    );
    assert_eq!(sidebar.hidden(&after, destination), [(*hidden, Hide::Page)]);
    assert_eq!(sidebar.label(head), Some("Reading"));
    for &child in [queued, hidden] {
        assert_eq!(after.visit(child).unwrap().parent, Some(head));
        assert!(after.is_waiting(child));
    }
    assert!(
        tree.view
            .request(&mut tree.browser, &tree.audible, &sidebar, Act::Back, &[])?
            .is_none()
    );
    Ok(())
}

#[test]
fn dropping_a_root_or_dropping_on_the_same_session_keeps_both_trees_intact() -> Result<()> {
    let (mut tree, source, url) = start()?;
    tree.commit(false, url.join("child")?)?;
    let child = tree.current().unwrap().visit;
    tree.commit(false, url.join("leaf")?)?;
    let leaf = tree.current().unwrap().visit;
    tree.browser.add_roots(&[url.join("destination")?])?;
    let before = tree.forest()?;
    let destination = before.tabs()[1].id;
    let mut sidebar = Organization::default();
    sidebar.reconcile(&before);
    sidebar.arrive(source, None, source.root());
    for (head, to) in [(source.root(), destination), (leaf, source)] {
        tree.change_with_panes(
            &before,
            Change::MoveBranch { head, to },
            &mut Panes::default(),
            &mut sidebar,
        )?;
        let after = tree.forest()?;
        assert_eq!(after.tabs().len(), 2);
        assert_eq!(after.visit(leaf).unwrap().parent, Some(child));
        assert!(!sidebar.reconcile(&after));
    }
    Ok(())
}
