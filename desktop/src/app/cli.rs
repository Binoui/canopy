use super::*;
use canopy::{agent, import::BrowserKind};
use std::ffi::OsString;

const HELP: &str = "Usage: canopy [--data-dir DIR] [ADDRESS...]
       canopy [--data-dir DIR] --import-chrome [PROFILE]
       canopy [--data-dir DIR] --import-chromium [PROFILE]
       canopy [--data-dir DIR] --import-brave [PROFILE]
       canopy [--data-dir DIR] --import-firefox [PROFILE]
       canopy [--data-dir DIR] --import-bookmarks PATH
       canopy [--data-dir DIR] --export-bookmarks PATH
       canopy [--data-dir DIR] session [--text] [--json]
       canopy [--data-dir DIR] session search WORDS... [--json]
       canopy [--data-dir DIR] session read PAGE [--capture ID] [--json]
       canopy [--data-dir DIR] session tree PAGE [--json]
       canopy [--data-dir DIR] session open ADDRESS... [--under PAGE] [--json]
       canopy [--data-dir DIR] session name TREE NAME... [--json]
       canopy [--data-dir DIR] session close TREE [--json]
       canopy [--data-dir DIR] session save TREE [--json]

Imports add history and bookmarks to the active Canopy profile. Chrome, Chromium
and Brave also supply cookies and saved passwords. Omit PROFILE to use the
first profile Canopy finds for that browser.

Session commands contact a running window. Use session --json to find page
and tree IDs. To allow open, name, close and save, turn on Let agents change
trees in Settings.";

pub(super) struct Launch {
    pub profile: Profile,
    pub profiles: canopy::profiles::Profiles,
    pub store: platform::Store,
    pub addresses: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Command {
    Browse(Vec<String>),
    Import(BrowserKind, Option<PathBuf>),
    ImportBookmarks(PathBuf),
    ExportBookmarks(PathBuf),
}

pub(super) fn launch(args: impl IntoIterator<Item = OsString>) -> Result<Option<Launch>> {
    let mut directory = None;
    #[cfg(debug_assertions)]
    let mut store = platform::Store::Keyring;
    #[cfg(not(debug_assertions))]
    let store = platform::Store::Keyring;
    let mut words = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") => {
                ensure!(directory.is_none(), "Use --data-dir only once.");
                directory = Some(PathBuf::from(
                    args.next().context("Missing data directory")?,
                ));
            }
            #[cfg(debug_assertions)]
            Some("--secret-store") => {
                ensure!(
                    args.next().as_deref() == Some("file".as_ref()),
                    "Expected --secret-store file"
                );
                store = platform::Store::File;
            }
            _ => words.push(arg),
        }
    }
    if words.iter().any(|w| w == "--help" || w == "-h") {
        println!("{HELP}");
        return Ok(None);
    }
    let profile = match directory {
        Some(dir) => Profile::in_directory(dir)?,
        None => Profile::default_in(&platform::data_home()?)?,
    };
    let dir = profile.directory();
    if let Some(call) = agent::parse(&words) {
        canopy::instance::print_answer(dir, call?)?;
        return Ok(None);
    }
    let command = parse(words)?;
    platform::prepare_profile(dir)?;
    let profiles = canopy::profiles::Profiles::open(dir)?;
    let target = || Profile::in_directory(profiles.active().directory(dir));
    match command {
        Command::Browse(addresses) => {
            return Ok(Some(Launch {
                profile,
                profiles,
                store,
                addresses,
            }));
        }
        Command::Import(kind, source) => imports::run(&target()?, store, kind, source)?,
        Command::ImportBookmarks(path) => {
            let html = std::fs::read_to_string(&path)
                .with_context(|| format!("Could not read {}.", path.display()))?;
            let profile = target()?;
            let added = canopy::browser::Browser::open(&profile.database())?
                .import_bookmarks_html(&html)?;
            imports::notify(&profile)?;
            let noun = if added == 1 { "bookmark" } else { "bookmarks" };
            println!("Imported {added} new {noun} from {}.", path.display());
        }
        Command::ExportBookmarks(path) => {
            let html =
                canopy::browser::Browser::open(&target()?.database())?.export_bookmarks_html()?;
            canopy::atomic_file::write(&path, html)
                .with_context(|| format!("Could not write {}.", path.display()))?;
            println!("Exported bookmarks to {}.", path.display());
        }
    }
    Ok(None)
}

fn parse(words: Vec<OsString>) -> Result<Command> {
    if let Some(flag) = words
        .first()
        .and_then(|w| w.to_str())
        .filter(|w| w.starts_with('-'))
    {
        let path = words.get(1);
        ensure!(
            words.len() <= 2 && !path.is_some_and(|p| p.as_encoded_bytes().starts_with(b"--")),
            "Use one import or export command at a time."
        );
        let path = path.map(PathBuf::from);
        return Ok(match flag {
            "--import-bookmarks" => {
                Command::ImportBookmarks(path.context("--import-bookmarks expects a file path.")?)
            }
            "--export-bookmarks" => {
                Command::ExportBookmarks(path.context("--export-bookmarks expects a file path.")?)
            }
            _ => {
                let kind = flag
                    .strip_prefix("--import-")
                    .and_then(BrowserKind::from_id)
                    .with_context(|| format!("Unexpected argument {flag}"))?;
                Command::Import(kind, path)
            }
        });
    }
    let mut addresses = Vec::new();
    for word in words {
        let input = word
            .into_string()
            .map_err(|_| anyhow::anyhow!("Expected a UTF-8 address."))?;
        ensure!(!input.starts_with('-'), "Unexpected argument {input}");
        addresses.push(input);
    }
    Ok(Command::Browse(addresses))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(args: &[&str]) -> Result<Command> {
        parse(args.iter().map(OsString::from).collect())
    }

    #[test]
    fn imports_allow_profile_paths_and_browsing_keeps_search_terms() -> Result<()> {
        assert_eq!(
            line(&["--import-brave"])?,
            Command::Import(BrowserKind::Brave, None)
        );
        assert_eq!(
            line(&["--import-firefox", "my profile"])?,
            Command::Import(BrowserKind::Firefox, Some("my profile".into()))
        );
        assert_eq!(
            line(&["fir & oak"])?,
            Command::Browse(vec!["fir & oak".into()])
        );
        Ok(())
    }

    #[test]
    fn refuse_mixed_commands_and_missing_paths() {
        for args in [
            &["--import-chrome", "--import-brave"][..],
            &["--import-chromium", "Default", "extra"],
            &["--export-bookmarks"],
            &["--import-bookmarks"],
            &["session", "--import-chrome"],
            &["example.org", "--import-firefox"],
        ] {
            assert!(line(args).is_err(), "{args:?}");
        }
    }
}
