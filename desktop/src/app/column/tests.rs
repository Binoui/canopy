use super::*;
use crate::app::tree::{Act, Tree};
use canopy::browser::{NavigationTarget, VisitState};
use std::path::Path;
use url::Url;

#[test]
fn opened_siblings_under_a_dismissed_link_stay_at_the_same_depth() -> anyhow::Result<()> {
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let root = Url::parse("https://example.test/")?;
    tree.act(Act::Go(root.clone(), NavigationTarget::Root))?;
    tree.commit(true, root.clone())?;
    let tab = tree.forest()?.tabs()[0].id;
    tree.commit(false, root.join("middle")?)?;
    let middle = tree.forest()?.current().unwrap();
    tree.commit(false, root.join("a")?)?;
    let a = tree.forest()?.current().unwrap();
    let back = tree.act(Act::Back)?.unwrap();
    tree.commit(true, back)?;
    tree.commit(false, root.join("b")?)?;
    let b = tree.forest()?.current().unwrap();

    let mut snapshot = tree.browser.snapshot()?;
    let link = snapshot.visits.iter_mut().find(|p| p.id == middle).unwrap();
    link.opened_at = None;
    link.dismissed_at = Some(link.created_at);
    link.state = VisitState::Queued;
    link.seat = None;
    let forest = ForestProjection::from_snapshot(snapshot, tree.browser.tree_states()?)?;
    assert!(!forest.is_drawn(middle));
    let full = Organization::default().column(&forest, tab, true, &tree.audible);
    let rows: Vec<_> = full.rows.iter().map(|r| (r.id, r.depth)).collect();
    assert_eq!(rows, [(tab.root(), 0), (a, 1), (b, 1)]);
    assert_eq!(
        full.trail(Some(b)),
        [Trail::Branch, Trail::Through(1), Trail::End]
    );
    Ok(())
}

fn fork() -> anyhow::Result<(Tree, TreeId, VisitId, VisitId, VisitId)> {
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let url = Url::parse("https://example.test/")?;
    tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
    tree.commit(true, url.clone())?;
    let tab = tree.forest()?.tabs()[0].id;
    tree.commit(false, url.join("sibling")?)?;
    let sibling = tree.current().unwrap().visit;
    let back = tree.act(Act::Back)?.unwrap();
    tree.commit(true, back)?;
    tree.commit(false, url.join("branch")?)?;
    let branch = tree.current().unwrap().visit;
    tree.commit(false, url.join("leaf")?)?;
    let leaf = tree.current().unwrap().visit;
    Ok((tree, tab, sibling, branch, leaf))
}

fn rows(org: &Organization, forest: &ForestProjection, tab: TreeId) -> Vec<(VisitId, usize)> {
    org.column(forest, tab, true, &HashSet::new())
        .rows
        .into_iter()
        .map(|r| (r.id, r.depth))
        .collect()
}

#[test]
fn trail_follows_pane_focus_past_siblings_and_stops_at_a_fold() -> anyhow::Result<()> {
    use Trail::*;
    let (tree, tab, sibling, branch, leaf) = fork()?;
    let forest = tree.forest()?;
    let mut org = Organization::default();
    let column = org.column(&forest, tab, true, &HashSet::new());
    assert_eq!(column.trail(Some(leaf)), [Branch, Through(1), Branch, End]);
    assert_eq!(column.trail(Some(sibling)), [Branch, End, Off, Off]);
    org.toggle_fold(branch);
    let folded = org.column(&forest, tab, true, &HashSet::new());
    assert_eq!(folded.trail(Some(leaf)), [Branch, Through(1), End]);
    assert_eq!(folded.trail(None), [Off; 3]);
    Ok(())
}

#[test]
fn a_deep_fork_shares_an_indent_but_only_the_focused_branch_is_highlighted() -> anyhow::Result<()> {
    use Trail::*;
    let (mut tree, tab, _, _, leaf) = fork()?;
    let url = Url::parse("https://example.test/")?;
    tree.commit(false, url.join("fork")?)?;
    tree.commit(false, url.join("first")?)?;
    let first = tree.current().unwrap().visit;
    let back = tree.act(Act::Back)?.unwrap();
    tree.commit(true, back)?;
    tree.commit(false, url.join("second")?)?;
    let forest = tree.forest()?;
    let mut org = Organization::default();
    let visible = HashSet::from([first]);
    let column = org.column(&forest, tab, true, &visible);
    assert_eq!(
        column.rows[4..]
            .iter()
            .map(Line::indent)
            .collect::<Vec<_>>(),
        [3, 3, 3]
    );
    assert_eq!(
        column.trail(forest.current())[4..],
        [Branch, Through(3), End]
    );
    assert_eq!(column.trail(Some(first))[4..], [Branch, End, Off]);
    org.toggle_fold(leaf);
    let folded = org.column(&forest, tab, true, &visible);
    assert_eq!(folded.trail(Some(first)), [Branch, Through(1), Branch, End]);
    Ok(())
}

#[test]
fn moves_follow_the_sidebar_tree_and_leave_back_history_alone() -> anyhow::Result<()> {
    let (mut tree, tab, sibling, branch, leaf) = fork()?;
    let root = tab.root();
    let forest = tree.forest()?;
    let mut org = Organization::default();
    assert!(org.move_row(&forest, branch, root, DropAt::Before));
    assert_eq!(
        rows(&org, &forest, tab),
        [(branch, 0), (leaf, 1), (root, 0), (sibling, 1)]
    );
    assert!(org.move_row(&forest, branch, root, DropAt::After));
    assert_eq!(
        rows(&org, &forest, tab),
        [(root, 0), (sibling, 1), (branch, 0), (leaf, 1)]
    );
    org.toggle_fold(branch);
    assert!(org.move_row(&forest, root, branch, DropAt::Inside));
    assert_eq!(
        rows(&org, &forest, tab),
        [(branch, 0), (leaf, 1), (root, 1), (sibling, 2)]
    );
    for at in [DropAt::Inside, DropAt::Before, DropAt::After] {
        assert!(!org.can_move(&forest, branch, sibling, at));
        assert!(!org.move_row(&forest, branch, sibling, at));
        assert!(!org.move_row(&forest, leaf, leaf, at));
    }
    assert!(org.move_row(&forest, root, leaf, DropAt::Before));
    assert_eq!(
        rows(&org, &forest, tab),
        [(branch, 0), (root, 1), (sibling, 2), (leaf, 1)]
    );
    assert_eq!(tree.forest()?, forest);
    let back = tree.act(Act::Back)?.unwrap();
    tree.commit(true, back)?;
    assert_eq!(tree.current().unwrap().visit, branch);
    let back = tree.act(Act::Back)?.unwrap();
    tree.commit(true, back)?;
    assert_eq!(tree.current().unwrap().visit, root);
    Ok(())
}

#[test]
fn hiding_a_page_promotes_children_and_nested_hides_restore_independently() -> anyhow::Result<()> {
    let (tree, tab, sibling, branch, leaf) = fork()?;
    let forest = tree.forest()?;
    let mut org = Organization::default();
    org.hide(branch, Hide::Page);
    assert_eq!(
        rows(&org, &forest, tab),
        [(tab.root(), 0), (sibling, 1), (leaf, 1)]
    );
    org.hide(leaf, Hide::Page);
    org.hide(tab.root(), Hide::Branch);
    assert!(
        org.column(&forest, tab, true, &HashSet::from([leaf]))
            .rows
            .is_empty()
    );
    assert_eq!(
        org.hidden(&forest, tab),
        [
            (tab.root(), Hide::Branch),
            (branch, Hide::Page),
            (leaf, Hide::Page)
        ]
    );
    org.restore(tab.root());
    org.restore(branch);
    assert_eq!(
        rows(&org, &forest, tab),
        [(tab.root(), 0), (sibling, 1), (branch, 1)]
    );
    org.restore(leaf);
    org.hide(branch, Hide::Branch);
    assert_eq!(rows(&org, &forest, tab), [(tab.root(), 0), (sibling, 1)]);
    assert_eq!(forest.current(), Some(leaf));
    Ok(())
}

#[test]
fn folded_counts_exclude_hidden_pages_and_compact_reveal_still_works() -> anyhow::Result<()> {
    let (tree, tab, sibling, branch, leaf) = fork()?;
    let forest = tree.forest()?;
    let mut org = Organization::default();
    org.hide(sibling, Hide::Page);
    org.toggle_fold(branch);
    let column = org.column(&forest, tab, true, &HashSet::from([leaf]));
    assert_eq!(column.rows.len(), 2);
    assert_eq!(column.hidden, 0);
    assert_eq!(column.rows[0].descendants, 2);
    let folded = &column.rows[1];
    assert!(folded.has_children && folded.folded);
    assert_eq!(column.trail(Some(leaf)), [Trail::Branch, Trail::End]);
    assert_eq!(folded.descendants, 1);
    org.toggle_fold(branch);
    let compact = org.column(&forest, tab, false, &HashSet::from([tab.root()]));
    assert_eq!(compact.hidden, 1);
    assert_eq!(compact.rows[1].skipped, [branch]);
    let revealed = org.column(&forest, tab, false, &HashSet::from([tab.root(), branch]));
    assert_eq!(revealed.hidden, 0);
    assert_eq!(revealed.rows[2].id, leaf);
    assert!(!revealed.rows[2].has_children);
    Ok(())
}

#[test]
fn profile_round_trip_keeps_aliases_and_places_new_children_under_moved_pages() -> anyhow::Result<()>
{
    let (mut tree, tab, sibling, branch, leaf) = fork()?;
    let profile = tempfile::tempdir()?;
    let dir = profile.path();
    let mut org = Organization::load(dir);
    org.rename(leaf, "  My page  ");
    org.hide(sibling, Hide::Page);
    assert!(org.move_row(&tree.forest()?, branch, tab.root(), DropAt::Before));
    org.toggle_fold(leaf);
    org.save(dir)?;
    tree.title("Updated title")?;
    tree.commit(false, "https://example.test/new".parse()?)?;
    let forest = tree.forest()?;
    let new = forest.current().unwrap();
    let mut loaded = Organization::load(dir);
    assert_eq!(loaded.label(leaf), Some("My page"));
    assert_eq!(forest.visit(leaf).unwrap().title, "Updated title");
    assert_eq!(
        rows(&loaded, &forest, tab),
        [(branch, 0), (leaf, 1), (tab.root(), 0)]
    );
    loaded.toggle_fold(leaf);
    assert_eq!(
        rows(&loaded, &forest, tab),
        [(branch, 0), (leaf, 1), (new, 2), (tab.root(), 0)]
    );
    loaded.rename(leaf, "  ");
    assert_eq!(loaded.label(leaf), None);
    Organization::default().save(dir)?;
    assert_eq!(Organization::load(dir).label(leaf), None);
    Ok(())
}

#[test]
fn the_first_edit_keeps_a_recovery_copy_of_unreadable_or_newer_preferences() -> anyhow::Result<()> {
    let (tree, tab, sibling, _, _) = fork()?;
    for bytes in ["{", r#"{"future":true}"#] {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        fs::write(dir.join(FILE), bytes)?;
        let mut org = Organization::load(dir);
        assert_eq!(rows(&org, &tree.forest()?, tab).len(), 4);
        org.rename(sibling, "Project");
        org.save(dir)?;
        org.save(dir)?;
        let backups = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        assert_eq!(backups.len(), 2);
        let backup = backups.iter().find(|f| f.file_name() != FILE).unwrap();
        assert_eq!(fs::read_to_string(backup.path())?, bytes);
        assert_eq!(Organization::load(dir).label(sibling), Some("Project"));
    }
    Ok(())
}

#[test]
fn missing_parents_and_foreign_visits_cannot_swallow_a_row() -> anyhow::Result<()> {
    let (mut tree, tab, sibling, branch, leaf) = fork()?;
    let mut org = Organization::default();
    assert!(org.move_row(&tree.forest()?, branch, sibling, DropAt::Inside));
    org.hide(sibling, Hide::Branch);
    let other = Url::parse("https://other.test/")?;
    tree.act(Act::Go(other.clone(), NavigationTarget::Root))?;
    tree.commit(true, other)?;
    let foreign = tree.current().unwrap().visit;
    let mut snapshot = tree.browser.snapshot()?;
    snapshot.visits.retain(|v| v.id != sibling);
    let forest = ForestProjection::from_snapshot(snapshot, tree.browser.tree_states()?)?;
    assert!(!org.move_row(&forest, branch, foreign, DropAt::Inside));
    assert!(!org.move_row(&forest, branch, sibling, DropAt::Before));
    assert!(org.hidden(&forest, tab).is_empty());
    assert_eq!(
        rows(&org, &forest, tab),
        [(tab.root(), 0), (branch, 1), (leaf, 2)]
    );
    Ok(())
}

#[test]
fn a_deep_branch_moves_and_folds_without_recursion() -> anyhow::Result<()> {
    let (tree, tab, sibling, branch, leaf) = fork()?;
    let mut snapshot = tree.browser.snapshot()?;
    let template = snapshot.current_visit().unwrap().clone();
    let mut last = leaf;
    for n in 1..=12_000 {
        let mut visit = template.clone();
        visit.id = format!("{n:026}").parse()?;
        visit.parent = Some(last);
        last = visit.id;
        snapshot.visits.push(visit);
    }
    snapshot.current = Some(last);
    let forest = ForestProjection::from_snapshot(snapshot, tree.browser.tree_states()?)?;
    let mut org = Organization::default();
    assert!(org.move_row(&forest, branch, sibling, DropAt::Inside));
    assert!(!org.can_move(&forest, sibling, last, DropAt::Inside));
    org.toggle_fold(sibling);
    let column = org.column(&forest, tab, true, &HashSet::new());
    assert_eq!(column.rows.len(), 2);
    assert_eq!(column.rows[1].descendants, 12_002);
    assert_eq!(column.trail(Some(last)), [Trail::Branch, Trail::End]);
    Ok(())
}

#[test]
fn cyclic_saved_positions_fall_back_to_history_order() -> anyhow::Result<()> {
    let (tree, tab, sibling, branch, leaf) = fork()?;
    let profile = tempfile::tempdir()?;
    let saved = serde_json::json!({
        "positions": { (branch.to_string()): { "parent": leaf, "index": 0 } }
    });
    fs::write(profile.path().join(FILE), saved.to_string())?;
    let org = Organization::load(profile.path());
    let forest = tree.forest()?;
    assert_eq!(
        rows(&org, &forest, tab),
        [(tab.root(), 0), (sibling, 1), (branch, 1), (leaf, 2)]
    );
    assert!(!org.can_move(&forest, sibling, leaf, DropAt::Inside));
    Ok(())
}
