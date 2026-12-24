use std::io::Cursor;

use image::{DynamicImage, ImageFormat};

use super::*;

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::new_rgba8(width, height)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn copies_image_once_preserves_the_original_and_pin_offline() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = home.path().join("forest.sqlite3");
    let mut browser = Browser::open(&db)?;
    let bytes = png(1200, 600);
    let first = browser.create_image(NavigationTarget::Root, "Lake", &bytes)?;
    let second = browser.create_image(NavigationTarget::ChildOf(first), "Again", &bytes)?;
    let first_tab = browser.image_tab(first)?;
    assert_eq!(first_tab, browser.image_tab(second)?);
    assert_eq!(browser.visit(second)?.parent, Some(first));
    assert_eq!(browser.visit(first)?.title, "Lake");
    assert_eq!(
        browser.visit(first)?.url.as_str(),
        format!("canopy:image/{}", files::digest(&bytes))
    );
    assert_eq!(
        image::image_dimensions(first_tab.preview.unwrap())?,
        (384, 192)
    );
    assert_eq!(std::fs::read(first_tab.original.unwrap())?, bytes);
    assert_eq!(
        std::fs::read_dir(directory(&browser.connection)?)?.count(),
        2
    );
    browser.clear_image_cache()?;
    assert!(browser.image_tab(first)?.original.is_some());
    browser.keep_image(first, true)?;
    let settings = ImageSettings {
        upload_originals: false,
        download: ImageDownload::Wifi,
    };
    browser.set_image_settings(settings)?;
    drop(browser);
    let browser = Browser::open(&db)?;
    assert_eq!(browser.image_settings()?, settings);
    let restored = browser.image_tab(second)?;
    assert!(restored.keep);
    assert_eq!(std::fs::read(restored.original.unwrap())?, bytes);
    Ok(())
}

#[test]
fn rejects_invalid_files_and_bounds_encoded_and_decoded_size_before_publication() -> Result<()> {
    let home = tempfile::tempdir()?;
    let mut browser = Browser::open(&home.path().join("forest.sqlite3"))?;
    let mut oversized = png(1, 1);
    oversized.resize(files::MAX_BYTES + 1, 0);
    for bytes in [oversized, png(16_385, 1), b"fake.png".to_vec()] {
        assert!(browser
            .create_image(NavigationTarget::Root, "Oops", &bytes)
            .is_err());
    }
    let missing = VisitId(Ulid::new());
    assert!(browser
        .create_image(NavigationTarget::ChildOf(missing), "Orphan", &png(1, 1))
        .is_err());
    assert_eq!(
        std::fs::read_dir(directory(&browser.connection)?)?.count(),
        0
    );
    assert!(browser.tree_states()?.is_empty());
    Ok(())
}

#[cfg(feature = "sync")]
mod transfers {
    use super::*;
    use crate::sync::Pass;

    fn enroll(browser: &mut Browser, account: &str) -> Result<()> {
        browser.ledger_bind(&Pass::for_test(), account, DeviceId(Ulid::new()))
    }

    fn acknowledge(browser: &mut Browser) -> Result<()> {
        let pass = Pass::for_test();
        while let Some(item) = browser.ledger_take_batch(&pass)? {
            browser.ledger_acked(&pass, item.seq)?;
        }
        Ok(())
    }

    #[test]
    fn original_upload_is_optional_and_bound_to_the_importing_account() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut b = Browser::open(&home.path().join("forest.db"))?;
        let mut settings = ImageSettings {
            upload_originals: false,
            download: ImageDownload::OnDemand,
        };
        b.set_image_settings(settings)?;
        let bytes = png(3, 5);
        let id = b.create_image(NavigationTarget::Root, "Lake", &bytes)?;
        enroll(&mut b, "first")?;
        let preview = b.next_image_transfer("first", 1, false)?.unwrap();
        assert_eq!(
            preview.action,
            Action::Upload(b.image_tab(id)?.preview.unwrap())
        );
        b.finish_image_transfer(preview, Completion::Uploaded, false)?;
        assert!(b.next_image_transfer("first", 1, false)?.is_none());
        settings.upload_originals = true;
        b.set_image_settings(settings)?;
        let original = b.next_image_transfer("first", 1, false)?.unwrap();
        assert_eq!(
            original.action,
            Action::Upload(b.image_tab(id)?.original.unwrap())
        );
        b.ledger_unbind(&Pass::for_test(), ledger::Disconnect::SignedOut)?;
        enroll(&mut b, "second")?;
        assert!(!b.finish_image_transfer(original, Completion::Uploaded, false)?);
        assert!(b.next_image_transfer("second", 1, false)?.is_none());
        assert!(b.next_image_transfer("first", 1, false)?.is_none());
        assert_eq!(std::fs::read(b.image_tab(id)?.original.unwrap())?, bytes);
        Ok(())
    }

    #[test]
    fn wifi_does_not_survive_restart_and_cache_clear_cancels_a_late_download() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = home.path().join("forest.db");
        let mut b = Browser::open(&db)?;
        enroll(&mut b, "owner")?;
        let bytes = png(3, 5);
        let hash = files::digest(&bytes);
        let tx = b.connection.transaction()?;
        let id = content::insert_content(
            &tx,
            NavigationTarget::Root,
            &format!("canopy:image/{hash}"),
            "Lake",
        )?;
        tx.commit()?;
        let job = b.next_image_transfer("owner", 1, false)?.unwrap();
        assert_eq!(job.action, Action::Download);
        let result = job.stage(&bytes)?;
        assert!(b.finish_image_transfer(job, result, false)?);
        b.set_image_settings(ImageSettings {
            upload_originals: true,
            download: ImageDownload::Wifi,
        })?;
        assert!(b.next_image_transfer("owner", 1, false)?.is_none());
        b.set_image_wifi(true)?;
        assert!(b.next_image_transfer("owner", 1, false)?.is_some());
        drop(b);
        let mut b = Browser::open(&db)?;
        assert!(b.next_image_transfer("owner", 1, false)?.is_none());
        b.request_image(id)?;
        let job = b.next_image_transfer("owner", 1, false)?.unwrap();
        assert!(job.stage(&png(4, 6)).is_err());
        let result = job.stage(&bytes)?;
        b.clear_image_cache()?;
        assert!(!b.finish_image_transfer(job, result, false)?);
        assert!(b.image_tab(id)?.original.is_none());
        assert!(b.image_tab(id)?.preview.is_some());
        b.keep_image(id, true)?;
        assert!(b.next_image_transfer("owner", 1, false)?.is_some());
        Ok(())
    }

    #[test]
    fn session_pins_follow_membership_and_survive_cache_clear() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = home.path().join("forest.db");
        let mut b = Browser::open(&db)?;
        enroll(&mut b, "owner")?;
        let root = b.create_note(NavigationTarget::Root, "Trip")?;
        let group = NamedSession {
            id: SessionId::fresh(),
            title: "Work".into(),
            trees: vec![TreeId(root)],
        };
        b.update_sessions(&[], std::slice::from_ref(&group))?;
        b.keep_session_images(group.id, true)?;
        drop(b);
        let mut b = Browser::open(&db)?;
        assert!(b.offline_sessions()?.contains(&group.id));
        let bytes = png(3, 5);
        let tx = b.connection.transaction()?;
        let id = content::insert_content(
            &tx,
            NavigationTarget::ChildOf(root),
            &format!("canopy:image/{}", files::digest(&bytes)),
            "Map",
        )?;
        tx.commit()?;
        for _ in 0..2 {
            let job = b.next_image_transfer("owner", 1, false)?.unwrap();
            assert_eq!(job.action, Action::Download);
            let result = job.stage(&bytes)?;
            assert!(b.finish_image_transfer(job, result, false)?);
        }
        b.clear_image_cache()?;
        assert!(b.image_tab(id)?.original.is_some());
        b.update_sessions(&[group], &[])?;
        b.clear_image_cache()?;
        assert!(b.image_tab(id)?.original.is_none());
        assert!(b.image_tab(id)?.preview.is_some());
        Ok(())
    }

    #[test]
    fn only_collects_after_the_last_reference_is_gone_and_acknowledged() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut b = Browser::open(&home.path().join("forest.db"))?;
        enroll(&mut b, "owner")?;
        let bytes = png(3, 5);
        let first = b.create_image(NavigationTarget::Root, "Lake", &bytes)?;
        let last = b.create_image(NavigationTarget::Root, "Another", &bytes)?;
        for _ in 0..2 {
            let job = b.next_image_transfer("owner", 1, true)?.unwrap();
            b.finish_image_transfer(job, Completion::Uploaded, true)?;
        }
        b.delete_branch(first)?;
        acknowledge(&mut b)?;
        assert!(b.next_image_transfer("owner", 1, true)?.is_none());
        let (undo, deleted, _) = b.delete_branch(last)?.unwrap();
        assert!(b.next_image_transfer("owner", 1, true)?.is_none());
        b.connection
            .execute("UPDATE image_files SET orphaned_at=1", [])?;
        assert!(b.next_image_transfer("owner", 1, true)?.is_none());
        acknowledge(&mut b)?;
        assert!(b.next_image_transfer("owner", 1, false)?.is_none());
        let remove = b.next_image_transfer("owner", 1, true)?.unwrap();
        assert_eq!(remove.action, Action::Delete);
        let restored = b.undo_delete(undo, &deleted)?[&last];
        assert!(!b.finish_image_transfer(remove, Completion::Deleted, true)?);
        let tab = b.image_tab(restored)?;
        let original = tab.original.unwrap();
        let preview = tab.preview.unwrap();
        assert_eq!(std::fs::read(&original)?, bytes);
        let recover = b.next_image_transfer("owner", 1, false)?.unwrap();
        assert_eq!(recover.action, Action::Upload(preview.clone()));
        b.finish_image_transfer(recover, Completion::Uploaded, false)?;
        b.delete_branch(restored)?;
        acknowledge(&mut b)?;
        b.connection
            .execute("UPDATE image_files SET orphaned_at=1", [])?;
        for _ in 0..2 {
            let job = b.next_image_transfer("owner", 1, true)?.unwrap();
            assert_eq!(job.action, Action::Delete);
            b.finish_image_transfer(job, Completion::Deleted, true)?;
        }
        assert!(!original.exists());
        assert!(!preview.exists());
        assert!(b.next_image_transfer("owner", 1, true)?.is_none());
        Ok(())
    }
}
