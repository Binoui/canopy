use super::*;
use canopy::{
    logins::Logins,
    secrets::{KeyringSecret, Purpose, SecretStore},
};
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use std::{fs, io::Write, process::Stdio};

fn cookies(dir: &Path, mut helper: Command) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;

    // Keep the marker outside web so clearing Chromium data cannot restore old sessions.
    let marker = dir.join("gtk-cookies-imported");
    if marker.try_exists()? {
        return Ok(());
    }
    let source = dir.with_file_name("canopy").join("profile/cookies");
    let cookies = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    ensure!(cookies.metadata()?.is_file(), "Expected a GTK cookie file");
    // Run before attaching any browser services. Only the read-only file goes in.
    let status = helper.arg("--import-gtk").stdin(cookies).status()?;
    ensure!(status.success(), "GTK cookie import failed ({status})");
    std::fs::File::create_new(marker)?;
    Ok(())
}

pub(super) fn run(
    dir: &Path,
    helper: impl Fn() -> Command,
    vault: Option<&Logins>,
    store: replication::Store,
) -> Option<String> {
    let source = dir.with_file_name("canopy");
    let mut failed = Vec::new();
    for (name, result) in [
        ("passwords", passwords(dir, &source, vault, store)),
        ("cookies", cookies(dir, helper())),
        ("local storage", storage(dir, &source, helper())),
    ] {
        if let Err(error) = result {
            eprintln!("GTK {name} migration failed: {error:#}");
            failed.push(name);
        }
    }
    (!failed.is_empty()).then(|| {
        format!(
            "Couldn’t import GTK {}. Canopy will retry on restart.",
            failed.join(", ")
        )
    })
}

fn passwords(
    dir: &Path,
    source: &Path,
    vault: Option<&Logins>,
    store: replication::Store,
) -> Result<()> {
    let marker = dir.join("gtk-passwords-imported");
    if marker.try_exists()? || !source.join("logins.sqlite3").try_exists()? {
        return Ok(());
    }
    let secrets: Box<dyn SecretStore> = match store {
        replication::Store::Keyring => Box::new(KeyringSecret::new(source, Purpose::Logins)),
        #[cfg(debug_assertions)]
        replication::Store::File => {
            Box::new(canopy::secrets::FileSecret::new(source, Purpose::Logins))
        }
    };
    vault
        .context("Vault unavailable")?
        .import_desktop_vault(source, secrets.as_ref())?;
    fs::File::create_new(marker)?;
    Ok(())
}

// WebKit's legacy database identifier uses zero for the scheme's default port.
fn origin(file: &str) -> Option<String> {
    let (scheme, rest) = file.strip_suffix(".localstorage")?.split_once('_')?;
    let (host, port) = rest.rsplit_once('_')?;
    if !matches!(scheme, "http" | "https")
        || host.is_empty()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
    {
        return None;
    }
    let port = port.parse::<u16>().ok()?;
    let mut url = Url::parse(&format!("{scheme}://{host}")).ok()?;
    if url.host_str()? != host {
        return None;
    }
    if port != 0 {
        url.set_port(Some(port)).ok()?;
    }
    Some(url.origin().ascii_serialization())
}

fn records(path: &Path) -> Result<Vec<(String, String)>> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let mut query = db.prepare("SELECT key, value FROM ItemTable")?;
    let mut rows = query.query([])?;
    let mut pairs = Vec::new();
    while let Some(row) = rows.next()? {
        let value = match row.get_ref(1)? {
            ValueRef::Text(_) => row.get(1)?,
            ValueRef::Blob(bytes) if bytes.len() % 2 == 0 => {
                let units: Vec<_> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect();
                String::from_utf16(&units)?
            }
            _ => bail!("Invalid WebKit local storage value"),
        };
        pairs.push((row.get(0)?, value));
    }
    Ok(pairs)
}

fn storage(dir: &Path, source: &Path, mut helper: Command) -> Result<()> {
    let marker = dir.join("gtk-storage-imported");
    let folder = source.join("profile/localstorage");
    if marker.try_exists()? || !folder.try_exists()? {
        return Ok(());
    }
    let mut child = helper
        .arg("--import-storage")
        .stdin(Stdio::piped())
        .spawn()?;
    let send = (|| -> Result<()> {
        let mut input = child.stdin.take().context("No storage import pipe")?;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let Some(site) = origin(&entry.file_name().to_string_lossy()) else {
                continue;
            };
            if !entry.file_type()?.is_file() {
                continue;
            }
            let pairs = records(&entry.path())?;
            if !pairs.is_empty() {
                writeln!(input, "{site}\t{}", serde_json::to_string(&pairs)?)?;
            }
        }
        Ok(())
    })();
    let status = child.wait()?;
    send?;
    ensure!(status.success(), "Chromium local storage import failed");
    fs::File::create_new(marker)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy::{address::WebOrigin, logins::Login, secret::Secret, secrets::FileSecret};

    #[test]
    fn only_canonical_web_origins() {
        assert_eq!(
            origin("https_example.org_0.localstorage").as_deref(),
            Some("https://example.org")
        );
        assert_eq!(
            origin("http_127.0.0.1_8042.localstorage").as_deref(),
            Some("http://127.0.0.1:8042")
        );
        for bad in [
            "file__0.localstorage",
            "https_a@b_0.localstorage",
            "http_127.1_123.localstorage",
            "https_a_0.localstorage-wal",
        ] {
            assert!(origin(bad).is_none());
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn vault_migrates_independently_of_cookie_marker_and_retries_with_correct_key() -> Result<()> {
        let home = tempfile::tempdir()?;
        let source = home.path().join("canopy");
        let dir = home.path().join("canopy-gpui");
        let open =
            |path: &Path| Logins::open_with(path, Box::new(FileSecret::new(path, Purpose::Logins)));
        let old = open(&source)?;
        let new = open(&dir)?;
        let site = WebOrigin::of(&Url::parse("https://example.org/")?).unwrap();
        let login = |user: &str| Login {
            origin: site.clone(),
            username: user.into(),
            password: Secret::new("fixture".into()),
            last_used: 1,
        };
        old.upsert_imported("fixture", &[login("a")])?;
        fs::File::create_new(dir.join("gtk-cookies-imported"))?;
        assert!(passwords(&dir, &source, None, replication::Store::File).is_err());
        passwords(&dir, &source, Some(&new), replication::Store::File)?;
        old.upsert_imported("fixture", &[login("b")])?;
        passwords(&dir, &source, Some(&new), replication::Store::File)?;
        assert_eq!(new.summary()?.accounts, 1);
        assert_eq!(new.secret(new.entries("")?[0].id)?.expose(), "fixture");
        Ok(())
    }
}
