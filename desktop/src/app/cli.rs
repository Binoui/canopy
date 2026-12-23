use super::*;
use canopy::agent;
use std::ffi::OsString;

const HELP: &str = "Usage: canopy [--data-dir DIR] [ADDRESS...]
       canopy [--data-dir DIR] session [--text] [--json]
       canopy [--data-dir DIR] session search WORDS... [--json]
       canopy [--data-dir DIR] session read PAGE [--capture ID] [--json]
       canopy [--data-dir DIR] session tree PAGE [--json]
       canopy [--data-dir DIR] session open ADDRESS... [--under PAGE] [--json]
       canopy [--data-dir DIR] session name TREE NAME... [--json]
       canopy [--data-dir DIR] session close TREE [--json]
       canopy [--data-dir DIR] session save TREE [--json]

Session commands contact a running window. Use session --json to find page
and tree IDs. To allow open, name, close and save, turn on Let agents change
trees in Settings.";

pub(super) struct Launch {
    pub profile: Profile,
    pub profiles: canopy::profiles::Profiles,
    pub store: platform::Store,
    pub addresses: Vec<String>,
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
    let mut addresses = Vec::new();
    for word in words {
        let input = word
            .into_string()
            .map_err(|_| anyhow::anyhow!("Expected a UTF-8 address."))?;
        ensure!(!input.starts_with('-'), "Unexpected argument {input}");
        addresses.push(input);
    }
    platform::prepare_profile(dir)?;
    let profiles = canopy::profiles::Profiles::open(dir)?;
    Ok(Some(Launch {
        profile,
        profiles,
        store,
        addresses,
    }))
}
