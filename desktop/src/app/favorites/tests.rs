use super::*;
use std::fs;

fn saved(home: &str) -> Favorite {
    Favorite {
        home: home.parse().unwrap(),
        title: "Work".into(),
        anchor: None,
        icon: None,
        image: None,
    }
}

#[test]
fn exact_addresses_keep_their_order_across_restarts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let first = saved("https://example.test/work?q=1#one");
    let second = saved("https://example.test/work?q=1#two");
    let third = saved("https://example.test/work?q=2#one");
    let mut list = Favorites::load(dir.path());
    for item in [&first, &second, &third, &first] {
        list.edit(dir.path(), FavoriteEdit::Add(item.clone()))?;
    }
    list.edit(dir.path(), FavoriteEdit::Move(second.home.clone(), -1))?;
    list.edit(dir.path(), FavoriteEdit::Move(first.home.clone(), 1))?;
    let mut list = Favorites::load(dir.path());
    let urls: Vec<_> = list.items().iter().map(|f| &f.home).collect();
    assert_eq!(urls, [&second.home, &third.home, &first.home]);
    for item in [first, second, third] {
        list.edit(dir.path(), FavoriteEdit::Remove(item.home))?;
    }
    assert!(Favorites::load(dir.path()).items().is_empty());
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
    ] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(FILE);
        fs::write(&path, data)?;
        let mut list = Favorites::load(dir.path());
        assert!(list.items().is_empty());
        assert_eq!(fs::read_to_string(&path)?, data);
        list.edit(dir.path(), FavoriteEdit::Add(saved("https://a.test/")))?;
        list.edit(dir.path(), FavoriteEdit::Add(saved("https://b.test/")))?;
        let backups = fs::read_dir(dir.path())?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|e| e.path() != path)
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(backups[0].path())?, data);
        assert_eq!(Favorites::load(dir.path()).items().len(), 2);
    }
    Ok(())
}

#[test]
fn a_failed_write_leaves_the_strip_unchanged() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut list = Favorites::load(dir.path());
    let item = saved("https://example.test/");
    list.edit(dir.path(), FavoriteEdit::Add(item.clone()))?;
    assert!(
        list.edit(
            &dir.path().join(FILE),
            FavoriteEdit::Remove(item.home.clone())
        )
        .is_err()
    );
    assert_eq!(list.items()[0].home, item.home);
    Ok(())
}

#[test]
fn resume_follows_the_linked_session_and_home_opens_the_saved_address() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let home = web_url("https://example.test/work")?;
    tree.act(Act::Go(home.clone(), NavigationTarget::Root))?;
    tree.commit(true, home.clone())?;
    tree.title("Team projects")?;
    let forest = tree.forest()?;
    let anchor = forest.current().unwrap();
    let session = forest.tree_of(anchor).unwrap();
    let mut list = Favorites::default();
    let (_, add) = list.toggle(forest.visit(anchor).unwrap());
    list.edit(dir.path(), add)?;
    let list = Favorites::load(dir.path());
    let favorite = &list.items()[0];
    assert_eq!(favorite.title, "Team projects");
    tree.commit(false, home.join("project")?)?;
    let child = tree.current().unwrap().visit;
    let other = home.join("unrelated")?;
    tree.act(Act::Go(other.clone(), NavigationTarget::Root))?;
    tree.commit(true, other)?;
    let forest = tree.forest()?;
    assert!(matches!(
        favorite.destination(FavoriteIntent::Resume, &forest, None, |t| t.last_visit),
        Some(Act::Select(id)) if id == child
    ));
    assert!(matches!(
        favorite.destination(FavoriteIntent::Home, &forest, None, |t| t.last_visit),
        Some(Act::Go(url, NavigationTarget::Root)) if url == home
    ));
    tree.change(&forest, Change::Close(session))?;
    let closed = tree.forest()?;
    assert!(closed.tree(session).is_some());
    let reopen = favorite.destination(FavoriteIntent::Resume, &closed, None, |t| t.last_visit);
    assert!(matches!(&reopen, Some(Act::Go(url, NavigationTarget::Root)) if url == &home));
    tree.change(&closed, Change::Undo)?;
    assert_eq!(favorite.session(&tree.forest()?).unwrap().id, session);
    Ok(())
}

#[test]
fn stale_links_open_once_and_redirects_keep_the_saved_address() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut tree = Tree::open(Path::new(":memory:"))?;
    let mut favorite = saved("https://example.test/login");
    favorite.anchor = Some("00000000000000000000000001".parse()?);
    let mut list = Favorites::default();
    list.edit(dir.path(), FavoriteEdit::Add(favorite.clone()))?;
    let forest = tree.forest()?;
    let open =
        |pending| favorite.destination(FavoriteIntent::Resume, &forest, pending, |t| t.last_visit);
    let (url, target) = tree.request(open(None).unwrap(), &[])?.unwrap();
    assert_eq!(url, favorite.home);
    let mut load = Load::new(1, url, target);
    load.bind_favorite = true;
    assert!(open(Some(&load)).is_none());
    tree.failed();
    assert!(
        Favorites::load(dir.path()).items()[0]
            .session(&forest)
            .is_none()
    );
    let (url, target) = tree.request(open(None).unwrap(), &[])?.unwrap();
    let mut retry = Load::new(2, url, target);
    retry.bind_favorite = true;
    tree.commit(true, web_url("https://example.test/dashboard")?)?;
    let visit = tree.current().unwrap().visit;
    let committed = tree.forest()?;
    let unrelated = Load::new(3, favorite.home.clone(), target);
    assert!(unrelated.favorite_binding(&committed).is_none());
    list.edit(dir.path(), retry.favorite_binding(&committed).unwrap())?;
    let list = Favorites::load(dir.path());
    let rebound = &list.items()[0];
    assert_eq!(rebound.home, favorite.home);
    assert_eq!(rebound.session(&tree.forest()?).unwrap().last_visit, visit);
    Ok(())
}
