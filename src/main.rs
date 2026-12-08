use std::{ffi::OsString, os::fd::AsRawFd, path::PathBuf};

use anyhow::{bail, Context, Result};
use canopy::{
    agent::{self, Call},
    instance::{self, Launch, Request},
    shortcuts::default_help_shortcuts,
};
use gtk::prelude::*;
use url::Url;

const DEFAULT_BLOCKLISTS: [&str; 3] = [
    "https://easylist.to/easylist/easylist.txt",
    "https://easylist.to/easylist/easyprivacy.txt",
    "https://easylist-downloads.adblockplus.org/liste_fr.txt",
];

const HELP_INTRO: &str = "Canopy

Usage: canopy [--data-dir PATH] [ADDRESS...]
       canopy [--data-dir PATH] --import-chrome [PROFILE]
       canopy [--data-dir PATH] --login-helper NAME
       canopy [--data-dir PATH] session [--json] [--text]
       canopy [--data-dir PATH] session search WORDS... [--json]
       canopy [--data-dir PATH] session read PAGE [--capture ID] [--json]
       canopy [--data-dir PATH] session tree PAGE [--json]
       canopy [--data-dir PATH] session open ADDRESS... [--under PAGE] [--json]
       canopy [--data-dir PATH] session name TREE NAME... [--json]
       canopy [--data-dir PATH] session close TREE [--json]
       canopy [--data-dir PATH] session save TREE [--json]

Each ADDRESS opens as a new tree, and the last one is shown. When Canopy is already
open on the same data directory, the addresses open in that window instead.

--import-chrome reads a Chrome profile's history, bookmarks, cookies and passwords,
then exits. PROFILE defaults to ~/.config/google-chrome/Default. Running it again
refreshes pages and adds cookies and encrypted passwords. Pages are not loaded.
The system keyring protects the password vault.

session prints what the running Canopy shows: the shown page, each open tree with its
pages, and the trees saved for later. --json prints it as JSON. --text adds the shown
page's visible text. It never starts Canopy.

session search lists past pages whose saved text, title, address or link text holds
WORDS. session read prints a page's text: live when Canopy holds the page, else the
text saved when it was read. --capture picks one saved text by the id search prints.
session tree lists every page of the tree PAGE is in, whether that tree is open, saved
for later or in History. PAGE is a page id, as session --json prints them. None of
them loads, opens or changes anything.

session open, name, close and save change trees. They work only while Settings → Let
agents change trees is on. session open makes each ADDRESS a new tree at the end of
the tabs, kept for later and not loaded until you select it. With --under, each
ADDRESS waits under PAGE instead, as a middle-clicked link does, and loads in the
background. It prints the id of each page. session name gives the tree TREE the name
NAME, and \"\" goes back to the automatic name. session close moves TREE to History, and
session save puts it in saved for later. TREE is the id of a tree's first page. None
of them changes the page on screen, so close and save refuse the tree you are in. NAME
cannot hold the words --json, -h, --help, --data-dir, --secret-store or --device-name,
which stay options wherever they stand.

--login-helper chooses where saved logins are kept, from the next start of Canopy.
NAME is a password manager's helper, a program called canopy-login-NAME next to
Canopy or on your PATH, or the path of one. \"vault\" goes back to the vault on this
computer.
";

const HELP_PROFILE: &str = "Your profile and browsing are kept in XDG_DATA_HOME/canopy.";

fn help() -> String {
    format!("{HELP_INTRO}\n{}\nChange keyboard shortcuts in Settings → Keyboard shortcuts.\n\n{HELP_PROFILE}", default_help_shortcuts())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Canopy: {error:#}");
        std::process::exit(1);
    }
}

#[derive(Debug, PartialEq)]
struct Invocation {
    data_dir: Option<PathBuf>,
    #[cfg(feature = "sync")]
    secret_store: Option<canopy::pages::SecretStoreKind>,
    #[cfg(feature = "sync")]
    device_name: Option<String>,
    command: Command,
}

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    /// `None` means the default Chrome profile.
    ImportChrome(Option<PathBuf>),
    /// `None` means the vault on this computer.
    LoginHelper(Option<String>),
    /// A `session` line, answered by the running Canopy.
    Ask(Call),
    Browse(Vec<Url>),
}

/// Takes the options every line accepts out wherever they stand, then reads what is left
/// as a `session` command or as a launch.
fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Invocation> {
    let mut data_dir = None;
    #[cfg(feature = "sync")]
    #[cfg_attr(
        not(any(test, debug_assertions, feature = "gui-smoke")),
        allow(unused_mut)
    )]
    let mut secret_store = None;
    #[cfg(feature = "sync")]
    let mut device_name = None;
    let mut help = false;
    let mut rest = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") => {
                data_dir = Some(PathBuf::from(
                    args.next().context("--data-dir expects a path.")?,
                ))
            }
            #[cfg(all(feature = "sync", any(test, debug_assertions, feature = "gui-smoke")))]
            Some("--secret-store") => {
                let kind = args
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .context("--secret-store expects keyring or file.")?;
                secret_store = Some(match kind.as_str() {
                    "keyring" => canopy::pages::SecretStoreKind::Keyring,
                    "file" => canopy::pages::SecretStoreKind::File,
                    other => bail!("Unknown --secret-store: {other}. Use keyring or file."),
                });
            }
            #[cfg(feature = "sync")]
            Some("--device-name") => {
                let name = args
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .filter(|s| !s.trim().is_empty())
                    .context("--device-name expects a non-empty name.")?;
                device_name = Some(name);
            }
            Some("--help" | "-h") => help = true,
            _ => rest.push(arg),
        }
    }
    let command = if help {
        Command::Help
    } else if let Some(call) = agent::parse(&rest) {
        Command::Ask(call?)
    } else {
        launch_command(rest)?
    };
    Ok(Invocation {
        data_dir,
        #[cfg(feature = "sync")]
        secret_store,
        #[cfg(feature = "sync")]
        device_name,
        command,
    })
}

fn launch_command(args: Vec<OsString>) -> Result<Command> {
    let mut import = None;
    let mut helper = None;
    let mut urls = Vec::new();
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--import-chrome") => {
                import = Some(match args.peek().and_then(|next| next.to_str()) {
                    Some(next) if !next.starts_with("--") => args.next().map(PathBuf::from),
                    _ => None,
                });
            }
            Some("--login-helper") => {
                let name = args
                    .next()
                    .and_then(|name| name.into_string().ok())
                    .filter(|name| !name.is_empty() && !name.starts_with("--"))
                    .context("--login-helper expects a helper's name, or vault.")?;
                helper = Some((name != "vault").then_some(name));
            }
            Some(option) if option.starts_with('-') => {
                bail!("Unknown option: {option}. Use --help.")
            }
            Some(address) => urls.push(canopy::address::from_command_line(address)?),
            None => bail!(
                "Cannot open {}. It is not a web address.",
                arg.to_string_lossy()
            ),
        }
    }
    Ok(match (import, helper) {
        (Some(_), Some(_)) => bail!("Use --import-chrome and --login-helper one at a time."),
        (Some(_), _) if !urls.is_empty() => bail!("--import-chrome does not open addresses."),
        (_, Some(_)) if !urls.is_empty() => bail!("--login-helper does not open addresses."),
        (Some(profile), None) => Command::ImportChrome(profile),
        (None, Some(helper)) => Command::LoginHelper(helper),
        (None, None) => Command::Browse(urls),
    })
}

fn run() -> Result<()> {
    let Invocation {
        data_dir,
        #[cfg(feature = "sync")]
        secret_store,
        #[cfg(feature = "sync")]
        device_name,
        command,
    } = parse_args(std::env::args_os().skip(1))?;
    let urls = match command {
        Command::Help => {
            println!("{}", help());
            return Ok(());
        }
        Command::ImportChrome(profile) => {
            let profile = match profile {
                Some(profile) => profile,
                None => PathBuf::from(
                    std::env::var_os("HOME").context("Set HOME or pass a profile path.")?,
                )
                .join(".config/google-chrome/Default"),
            };
            return import_chrome(&prepare_data_dir(data_dir)?, &profile);
        }
        Command::LoginHelper(name) => {
            return choose_login_helper(&prepare_data_dir(data_dir)?, name.as_deref())
        }
        Command::Ask(Call { ask, json }) => {
            let answer = instance::ask(&data_dir_path(data_dir)?, &ask)?;
            let out = if json {
                format!("{answer:#}\n")
            } else {
                agent::render(&ask, &answer)
            };
            // A reader that stops early, such as `head`, is not an error.
            use std::io::Write;
            return match std::io::stdout().lock().write_all(out.as_bytes()) {
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                written => Ok(written?),
            };
        }
        Command::Browse(urls) => urls,
    };
    let data_dir = prepare_data_dir(data_dir)?;
    let request = Request {
        urls,
        activation: ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
            .into_iter()
            .find_map(|name| std::env::var(name).ok().filter(|token| !token.is_empty())),
    };
    let instance = match instance::launch(&data_dir, &request)? {
        Launch::Primary(instance) => instance,
        Launch::Forwarded => return Ok(()),
    };
    if std::env::var_os("CANOPY_BLOCKLISTS").is_none() {
        std::env::set_var("CANOPY_BLOCKLISTS", DEFAULT_BLOCKLISTS.join(" "));
    }
    canopy::init_desktop()?;
    #[cfg(feature = "sync")]
    let ui = {
        let mut sync_config = canopy::pages::SyncConfig::from_env();
        if let Some(store) = secret_store {
            sync_config.secret_store = store;
        }
        if let Some(name) = device_name {
            sync_config.device_name = Some(name);
        }
        canopy::ui::Ui::new_with_sync(&data_dir, sync_config)?
    };
    #[cfg(not(feature = "sync"))]
    let ui = canopy::ui::Ui::new(&data_dir)?;
    ui.window.connect_delete_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });
    ui.window.show_all();
    ui.resume(&request.urls)?;
    glib::unix_fd_add_local(instance.as_raw_fd(), glib::IOCondition::IN, move |_, _| {
        let answered = instance.answer(
            |request| {
                let opened = ui.open(&request.urls);
                ui.bring_forward(request.activation.as_deref());
                opened
            },
            |ask, reply| ui.answer(ask, move |answer| reply.send(answer)),
        );
        if let Err(error) = answered {
            eprintln!("Canopy: {error:#}");
        }
        glib::ControlFlow::Continue
    });
    gtk::main();
    Ok(())
}

/// Records where saved logins are kept. A helper that cannot be found is refused, so a
/// typing mistake does not leave Canopy without its logins.
fn choose_login_helper(data_dir: &std::path::Path, name: Option<&str>) -> Result<()> {
    use canopy::{login_helper, logins::LoginProvider};
    let keeper = match name {
        Some(name) => login_helper::LoginHelper::find(name)?.name(),
        None => "the vault on this computer".to_owned(),
    };
    login_helper::configure(data_dir, name)?;
    println!("Saved logins are kept in {keeper}, from the next start of Canopy.");
    Ok(())
}

fn data_dir_path(chosen: Option<PathBuf>) -> Result<PathBuf> {
    Ok(match chosen {
        Some(path) => path,
        None => std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .context("Set XDG_DATA_HOME or use --data-dir.")?
            .join("canopy"),
    })
}

fn prepare_data_dir(chosen: Option<PathBuf>) -> Result<PathBuf> {
    let data_dir = data_dir_path(chosen)?;
    let new_directory = !data_dir.exists();
    std::fs::create_dir_all(&data_dir)?;
    if new_directory {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(data_dir)
}

fn import_chrome(data_dir: &std::path::Path, profile: &std::path::Path) -> Result<()> {
    let chrome = canopy::import::chrome_profile(profile)?;
    let added = canopy::browser::Browser::open(&data_dir.join("forest.sqlite3"))?.import_pages(
        &chrome.source,
        &chrome.pages,
        &chrome.bookmarks,
    )?;
    println!(
        "Imported {} history pages from Chrome profile {}, {added} new bookmarks.",
        chrome.pages.len(),
        chrome.name
    );
    let mut failed = false;
    match chrome.logins {
        Ok(read) => {
            let result = canopy::logins::Logins::open(data_dir)
                .and_then(|mut vault| vault.upsert_imported(&chrome.source, &read.items));
            match result {
                Ok(count) => println!(
                    "Imported {count} passwords into the encrypted vault{}.",
                    skipped(&read.skipped)
                ),
                Err(error) => {
                    failed = true;
                    println!("Passwords not imported. {error}");
                }
            }
        }
        Err(error) => {
            failed = true;
            println!("Passwords not imported. {error}");
        }
    }
    match chrome.cookies {
        Ok(read) => match canopy::cookies::Inbox::new(data_dir).post(&read.items) {
            Ok(count) => println!(
                "Imported {count} cookies{}. Canopy adds them now if it is open, or when it starts.",
                skipped(&read.skipped)
            ),
            Err(_) => { failed = true; println!("Cookies not imported. Could not post imported cookies."); }
        },
        Err(error) => { failed = true; println!("Cookies not imported. {error}"); }
    }
    if failed {
        bail!("Part of the profile was not imported. Resolve the section errors and run the command again.");
    }
    Ok(())
}

/// ", skipped 12 expired, 3 duplicate", or nothing when no row was skipped.
fn skipped(counts: &std::collections::BTreeMap<canopy::import::SkipReason, usize>) -> String {
    if counts.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = counts
        .iter()
        .map(|(reason, count)| format!("{count} {}", reason.label()))
        .collect();
    format!(", skipped {}", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Invocation> {
        parse_args(args.iter().map(OsString::from))
    }

    fn urls(addresses: &[&str]) -> Command {
        Command::Browse(addresses.iter().map(|a| Url::parse(a).unwrap()).collect())
    }

    #[test]
    fn a_session_line_takes_the_data_dir_before_or_after_the_command() {
        let session = |json, text| {
            Command::Ask(Call {
                ask: agent::Ask::Look(agent::Look::Session { text }),
                json,
            })
        };
        let command = |args: &[&str]| parse(args).map(|invocation| invocation.command);
        assert_eq!(command(&["session"]).unwrap(), session(false, false));
        assert_eq!(
            command(&["session", "--text", "--json"]).unwrap(),
            session(true, true)
        );
        for line in [
            &["--data-dir", "/d", "session", "--json"][..],
            &["session", "--json", "--data-dir", "/d"],
            &["session", "--data-dir", "/d", "--json"],
        ] {
            let invocation = parse(line).unwrap();
            assert_eq!(invocation.data_dir, Some(PathBuf::from("/d")), "{line:?}");
            assert_eq!(invocation.command, session(true, false), "{line:?}");
        }
        let page = "01JEXK3V7Q8N4M2P6R9T0W1Y2Z";
        let read = parse(&[
            "session",
            "read",
            page,
            "--data-dir",
            "/d",
            "--capture",
            "3",
        ])
        .unwrap();
        assert_eq!(read.data_dir, Some(PathBuf::from("/d")));
        assert_eq!(
            read.command,
            Command::Ask(Call {
                ask: agent::Ask::Look(agent::Look::Read {
                    page: page.parse().unwrap(),
                    capture: Some(3),
                }),
                json: false,
            })
        );
        let named = parse(&["session", "name", page, "Tokio", "--data-dir", "/d", "docs"]).unwrap();
        assert_eq!(named.data_dir, Some(PathBuf::from("/d")));
        assert_eq!(
            named.command,
            Command::Ask(Call {
                ask: agent::Ask::Change(agent::Change::Name {
                    tree: page.parse().unwrap(),
                    name: "Tokio docs".into(),
                }),
                json: false,
            })
        );
        let opened = parse(&[
            "session",
            "open",
            "example.org",
            "--under",
            page,
            "--data-dir",
            "/d",
        ])
        .unwrap();
        assert_eq!(opened.data_dir, Some(PathBuf::from("/d")));
        assert_eq!(
            opened.command,
            Command::Ask(Call {
                ask: agent::Ask::Change(agent::Change::Open {
                    urls: vec![Url::parse("https://example.org/").unwrap()],
                    under: Some(page.parse().unwrap()),
                }),
                json: false,
            })
        );
        assert!(command(&["--json"]).is_err(), "--json belongs to session");
        assert!(command(&["session", "example.org"]).is_err());
        assert!(command(&["example.org", "session"]).is_err());
        assert!(command(&["session", "--import-chrome"]).is_err());
    }

    #[test]
    fn a_tree_name_holds_every_word_but_the_options_of_the_line() {
        let page = "01M9BJ4F6CCFTXK0HH2Z7Z942V";
        let named = |words: &[&str]| {
            let line = [&["session", "name", page][..], words].concat();
            parse(&line).unwrap()
        };
        let name = |invocation: &Invocation| match &invocation.command {
            Command::Ask(Call {
                ask: agent::Ask::Change(agent::Change::Name { name, .. }),
                json,
            }) => (name.clone(), *json),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            name(&named(&["--draft", "-x", "--", "notes"])),
            ("--draft -x -- notes".into(), false)
        );
        assert_eq!(
            name(&named(&["Rust", "--json", "async"])),
            ("Rust async".into(), true)
        );
        for help in ["-h", "--help"] {
            assert_eq!(named(&["Rust", help, "async"]).command, Command::Help);
        }
        let moved = named(&["Rust", "--data-dir", "/d", "async"]);
        assert_eq!(name(&moved), ("Rust async".into(), false));
        assert_eq!(moved.data_dir, Some(PathBuf::from("/d")));
        #[cfg(feature = "sync")]
        {
            let device = named(&["Rust", "--device-name", "Laptop", "async"]);
            assert_eq!(name(&device), ("Rust async".into(), false));
            assert_eq!(device.device_name.as_deref(), Some("Laptop"));
            let store = named(&["Rust", "--secret-store", "file", "async"]);
            assert_eq!(name(&store), ("Rust async".into(), false));
            assert!(store.secret_store.is_some());
        }
    }

    #[test]
    fn login_helper_takes_a_name_and_nothing_else() {
        let command = |args: &[&str]| parse(args).map(|invocation| invocation.command);
        assert_eq!(
            command(&["--login-helper", "bitwarden"]).unwrap(),
            Command::LoginHelper(Some("bitwarden".into()))
        );
        assert_eq!(
            command(&["--login-helper", "vault"]).unwrap(),
            Command::LoginHelper(None)
        );
        assert!(command(&["--login-helper"]).is_err());
        assert!(command(&["--login-helper", "--data-dir"]).is_err());
        assert!(command(&["--login-helper", "bitwarden", "example.org"]).is_err());
        assert!(command(&["--login-helper", "bitwarden", "--import-chrome"]).is_err());
    }

    #[test]
    fn addresses_open_in_order_with_the_chosen_data_dir() {
        assert_eq!(
            parse(&[
                "https://example.org/a",
                "--data-dir",
                "/tmp/c",
                "example.com",
                "localhost:8080/x"
            ])
            .unwrap(),
            Invocation {
                data_dir: Some("/tmp/c".into()),
                #[cfg(feature = "sync")]
                secret_store: None,
                #[cfg(feature = "sync")]
                device_name: None,
                command: urls(&[
                    "https://example.org/a",
                    "https://example.com/",
                    "http://localhost:8080/x"
                ]),
            }
        );
        assert_eq!(parse(&[]).unwrap().command, urls(&[]));
    }

    #[test]
    fn shortcut_help_descriptions_align() {
        let columns: Vec<_> = default_help_shortcuts()
            .lines()
            .map(|line| {
                let (label, rest) = line.split_once("  ").unwrap();
                label.chars().count() + 2 + rest.len() - rest.trim_start().len()
            })
            .collect();
        assert!(
            !columns.is_empty() && columns.iter().all(|column| *column == 23),
            "shortcut description columns: {columns:?}"
        );
    }

    #[test]
    fn help_lists_default_shortcuts_and_mentions_settings() {
        assert_eq!(
            format!("{}\n", help()),
            include_str!("../tests/fixtures/shortcut-help.txt")
        );
    }

    #[test]
    fn help_and_import_keep_their_meaning() {
        assert_eq!(
            parse(&["https://example.org", "-h"]).unwrap().command,
            Command::Help
        );
        assert_eq!(parse(&["--help"]).unwrap().command, Command::Help);
        assert_eq!(
            parse(&["--import-chrome"]).unwrap().command,
            Command::ImportChrome(None)
        );
        assert_eq!(
            parse(&["--import-chrome", "/p", "--data-dir", "/d"]).unwrap(),
            Invocation {
                data_dir: Some("/d".into()),
                #[cfg(feature = "sync")]
                secret_store: None,
                #[cfg(feature = "sync")]
                device_name: None,
                command: Command::ImportChrome(Some("/p".into())),
            }
        );
    }

    #[test]
    fn anything_but_a_web_address_is_refused() {
        for args in [
            &["file:///etc/passwd"][..],
            &["mailto:someone@example.org"],
            &["some words"],
            &["notanaddress"],
            &["https://"],
            &["https://example.org", "javascript:alert(1)"],
            &["--private"],
            &["--data-dir"],
            &["--import-chrome", "/p", "https://example.org"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        let error = parse(&["file:///etc/passwd"]).unwrap_err().to_string();
        assert!(error.contains("file:///etc/passwd"), "{error}");
    }
}
