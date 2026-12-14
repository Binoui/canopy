//! Memory-only unread mail across pluggable sources.

mod feed;
mod gmail;
pub mod helper;
mod marks;
#[cfg(feature = "desktop")]
mod watch;

pub use gmail::Origin;
pub use marks::Unmarked;
#[cfg(feature = "desktop")]
pub use watch::MailWatch;

use url::Url;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceId(String);

impl SourceId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn gmail() -> Self {
        Self("gmail".to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedSource {
    pub source: SourceId,
    pub label: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignedOut {
    pub source: SourceId,
    pub label: String,
    pub address: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LogoPolicy {
    ProviderProxy(Origin),
    MonogramOnly,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SourceCapabilities {
    pub can_mark_read: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MailAsk {
    Check,
    MarkRead {
        source: SourceId,
        address: String,
        id: String,
    },
    Unlock {
        source: SourceId,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessageId(String);

impl MessageId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trouble {
    Unreachable,
    Unreadable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceTrouble {
    pub source: SourceId,
    pub label: String,
    pub trouble: Trouble,
    pub read_at: i64,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceSnapshot {
    pub source: SourceId,
    pub label: String,
    pub accounts: Vec<Account>,
    pub read_at: i64,
    pub trouble: Option<Trouble>,
    pub trouble_detail: Option<String>,
    pub locked: bool,
}

impl SourceSnapshot {
    pub fn empty(source: SourceId, label: impl Into<String>) -> Self {
        Self {
            source,
            label: label.into(),
            accounts: vec![],
            read_at: 0,
            trouble: None,
            trouble_detail: None,
            locked: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mail {
    pub accounts: Vec<Account>,
    pub locked_sources: Vec<LockedSource>,
    pub read_at: i64,
    pub trouble: Option<Trouble>,
    pub troubles: Vec<SourceTrouble>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub source: SourceId,
    pub source_label: String,
    pub address: String,
    pub unread: u32,
    pub messages: Vec<Message>,
    pub inbox: Option<Url>,
    pub logo_policy: LogoPolicy,
    pub can_mark_read: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: MessageId,
    pub from: String,
    pub from_address: Option<String>,
    pub subject: String,
    pub snippet: String,
    pub issued: Option<i64>,
    pub link: Option<Url>,
    pub can_mark_read: bool,
    pub unmarked: Option<Unmarked>,
    pub unmarked_detail: Option<String>,
}

#[cfg(feature = "desktop")]
pub trait MailSource {
    fn id(&self) -> &SourceId;
    fn label(&self) -> &str;
    fn snapshot(&self) -> SourceSnapshot;
    fn connect_changed(&self, callback: Box<dyn Fn(Vec<SignedOut>)>);
    fn check_soon(&self);
    fn mark_read(&self, address: &str, id: &str);
    fn unlock(&self) {}
    fn notice_page(&self, _url: &Url, _title: &str) {}
    fn stop(&self);
}

impl Mail {
    pub fn merge(snapshots: &[SourceSnapshot]) -> Self {
        let mut accounts: Vec<Account> = Vec::new();
        let mut locked_sources = Vec::new();
        let mut read_at = 0;
        let mut troubles = Vec::new();
        for snapshot in snapshots {
            for account in &snapshot.accounts {
                if !accounts.iter().any(|seen| {
                    seen.source == account.source
                        && seen.address.eq_ignore_ascii_case(&account.address)
                }) {
                    accounts.push(account.clone());
                }
            }
            if snapshot.locked {
                locked_sources.push(LockedSource {
                    source: snapshot.source.clone(),
                    label: snapshot.label.clone(),
                });
            }
            read_at = read_at.max(snapshot.read_at);
            if let Some(trouble) = snapshot.trouble {
                troubles.push(SourceTrouble {
                    source: snapshot.source.clone(),
                    label: snapshot.label.clone(),
                    trouble,
                    read_at: snapshot.read_at,
                    detail: snapshot.trouble_detail.clone(),
                });
            }
        }
        let trouble = troubles.first().map(|t| t.trouble);
        Self {
            accounts,
            locked_sources,
            read_at,
            trouble,
            troubles,
        }
    }

    pub fn unread(&self) -> u32 {
        self.accounts
            .iter()
            .fold(0u32, |n, a| n.saturating_add(a.unread))
    }

    pub fn link_for(&self, source: &str, address: &str, id: &str) -> Option<&Url> {
        let account = self
            .accounts
            .iter()
            .find(|a| a.source.as_str() == source && a.address == address)?;
        account
            .messages
            .iter()
            .find(|m| m.id.as_str() == id)
            .and_then(|m| m.link.as_ref())
            .or(account.inbox.as_ref())
    }

    pub fn inbox(&self, source: &str, address: &str) -> Option<&Url> {
        self.accounts
            .iter()
            .find(|a| a.source.as_str() == source && a.address == address)
            .and_then(|a| a.inbox.as_ref())
    }

    pub fn logo_policy_for(&self, source: &str) -> Option<&LogoPolicy> {
        self.accounts
            .iter()
            .find(|a| a.source.as_str() == source)
            .map(|a| &a.logo_policy)
    }
}

#[cfg(test)]
pub(crate) fn fixture_snapshot() -> SourceSnapshot {
    let body = br#"<feed><title>Inbox for ana@example.test</title><fullcount>3</fullcount><entry><id>tag:111</id><title>A subject</title><summary>A snippet</summary><author><name>A sender</name></author><issued>2026-11-17T09:12:33Z</issued></entry></feed>"#;
    let feed::Outcome::Inbox(account) = feed::read(
        Some(&feed::Answer {
            status: 200,
            location: None,
            body,
        }),
        &Origin::gmail(),
        gmail::AccountNumber::new(0).unwrap(),
    ) else {
        panic!("fixture must parse")
    };
    SourceSnapshot {
        source: SourceId::gmail(),
        label: gmail::LABEL.to_owned(),
        accounts: vec![*account],
        read_at: 1_794_906_753_000,
        trouble: None,
        trouble_detail: None,
        locked: false,
    }
}

#[cfg(all(test, feature = "desktop"))]
pub(crate) fn fixture() -> Mail {
    Mail::merge(&[fixture_snapshot()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_account(
        source: &str,
        label: &str,
        address: &str,
        inbox: Option<&str>,
        link: Option<&str>,
    ) -> Account {
        Account {
            source: SourceId::new(source),
            source_label: label.to_owned(),
            address: address.to_owned(),
            unread: 1,
            messages: vec![Message {
                id: MessageId::new("m1"),
                from: "Alice".to_owned(),
                from_address: Some("alice@acme.test".to_owned()),
                subject: "Hello".to_owned(),
                snippet: "Body".to_owned(),
                issued: Some(1_794_906_753_000),
                link: link.map(|u| Url::parse(u).unwrap()),
                can_mark_read: false,
                unmarked: None,
                unmarked_detail: None,
            }],
            inbox: inbox.map(|u| Url::parse(u).unwrap()),
            logo_policy: LogoPolicy::MonogramOnly,
            can_mark_read: false,
        }
    }

    #[test]
    fn merges_multiple_sources_deterministically_and_scopes_links_by_source() {
        let gmail_snap = SourceSnapshot {
            source: SourceId::gmail(),
            label: "Gmail".to_owned(),
            accounts: vec![synthetic_account(
                "gmail",
                "Gmail",
                "ana@example.test",
                Some("https://mail.google.com/mail/u/ana@example.test"),
                Some("https://mail.google.com/mail/u/0?message_id=m1"),
            )],
            read_at: 100,
            trouble: None,
            trouble_detail: None,
            locked: false,
        };
        let fastmail_snap = SourceSnapshot {
            source: SourceId::new("fastmail"),
            label: "Fastmail".to_owned(),
            accounts: vec![synthetic_account(
                "fastmail",
                "Fastmail",
                "ana@example.test",
                Some("https://app.fastmail.com/mail/Inbox"),
                Some("https://app.fastmail.com/mail/Inbox/T1"),
            )],
            read_at: 250,
            trouble: Some(Trouble::Unreachable),
            trouble_detail: None,
            locked: false,
        };
        let imap_snap = SourceSnapshot {
            source: SourceId::new("imap"),
            label: "IMAP".to_owned(),
            accounts: vec![synthetic_account(
                "imap",
                "IMAP",
                "ana@example.test",
                None,
                None,
            )],
            read_at: 200,
            trouble: None,
            trouble_detail: None,
            locked: true,
        };

        let mail = Mail::merge(&[gmail_snap, fastmail_snap, imap_snap]);
        assert_eq!(mail.accounts.len(), 3);
        assert_eq!(
            mail.locked_sources,
            vec![LockedSource {
                source: SourceId::new("imap"),
                label: "IMAP".to_owned(),
            }]
        );
        assert_eq!(mail.unread(), 3);
        assert_eq!(mail.read_at, 250);
        assert_eq!(mail.trouble, Some(Trouble::Unreachable));
        assert_eq!(
            mail.troubles,
            vec![SourceTrouble {
                source: SourceId::new("fastmail"),
                label: "Fastmail".to_owned(),
                trouble: Trouble::Unreachable,
                read_at: 250,
                detail: None,
            }]
        );
        assert_eq!(
            mail.link_for("gmail", "ana@example.test", "m1")
                .map(Url::as_str),
            Some("https://mail.google.com/mail/u/0?message_id=m1")
        );
        assert_eq!(
            mail.link_for("fastmail", "ana@example.test", "m1")
                .map(Url::as_str),
            Some("https://app.fastmail.com/mail/Inbox/T1")
        );
        assert_eq!(
            mail.link_for("fastmail", "ana@example.test", "missing")
                .map(Url::as_str),
            Some("https://app.fastmail.com/mail/Inbox")
        );
        assert_eq!(mail.link_for("imap", "ana@example.test", "m1"), None);
        assert_eq!(mail.inbox("imap", "ana@example.test"), None);
        assert_eq!(
            mail.inbox("fastmail", "ana@example.test").map(Url::as_str),
            Some("https://app.fastmail.com/mail/Inbox")
        );
        assert_eq!(mail.link_for("other", "ana@example.test", "m1"), None);
    }

    #[test]
    fn merge_deduplicates_same_source_and_address_case_insensitively() {
        let dup_gmail = SourceSnapshot {
            source: SourceId::gmail(),
            label: "Gmail".to_owned(),
            accounts: vec![
                synthetic_account("gmail", "Gmail", "ana@example.test", None, None),
                synthetic_account("gmail", "Gmail", "ANA@example.test", None, None),
            ],
            read_at: 100,
            trouble: None,
            trouble_detail: None,
            locked: false,
        };
        let fastmail = SourceSnapshot {
            source: SourceId::new("fastmail"),
            label: "Fastmail".to_owned(),
            accounts: vec![synthetic_account(
                "fastmail",
                "Fastmail",
                "ana@example.test",
                None,
                None,
            )],
            read_at: 100,
            trouble: None,
            trouble_detail: None,
            locked: false,
        };
        let mail = Mail::merge(&[dup_gmail, fastmail]);
        assert_eq!(mail.accounts.len(), 2);
        assert_eq!(mail.accounts[0].source, SourceId::gmail());
        assert_eq!(mail.accounts[0].address, "ana@example.test");
        assert_eq!(mail.accounts[1].source, SourceId::new("fastmail"));
        assert_eq!(mail.unread(), 2);
    }
}
