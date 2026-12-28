use super::local;
use anyhow::{Context as _, Result, ensure};
use canopy::address::WebOrigin;
use canopy_desktop::page::FormEntry;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

const FILE: &str = "forms.json";
const MAX_SITES: usize = 100;
const MAX_ENTRIES: usize = 64;
const MAX_VALUE: usize = 256;

pub(crate) struct Suggestion {
    pub title: String,
    pub detail: String,
    pub values: BTreeMap<String, String>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Site {
    origin: String,
    entries: Vec<(String, String)>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Forms {
    enabled: bool,
    history: Vec<Site>,
    contacts: Vec<Contact>,
    #[serde(skip)]
    recover: bool,
}

impl Default for Forms {
    fn default() -> Self {
        Self {
            enabled: true,
            history: Vec::new(),
            contacts: Vec::new(),
            recover: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Part {
    Name,
    Email,
    Tel,
    GivenName,
    FamilyName,
    Organization,
    AddressLine1,
    AddressLine2,
    AddressLevel2,
    AddressLevel1,
    PostalCode,
    CountryName,
}

impl Part {
    pub(super) const ALL: [(Self, &str, &str); 12] = [
        (Self::Name, "name", "Full name"),
        (Self::Email, "email", "Email"),
        (Self::Tel, "tel", "Phone"),
        (Self::GivenName, "given-name", "First name"),
        (Self::FamilyName, "family-name", "Last name"),
        (Self::Organization, "organization", "Organization"),
        (Self::AddressLine1, "address-line1", "Street address"),
        (Self::AddressLine2, "address-line2", "Apartment or suite"),
        (Self::AddressLevel2, "address-level2", "City"),
        (Self::AddressLevel1, "address-level1", "State or region"),
        (Self::PostalCode, "postal-code", "Postal code"),
        (Self::CountryName, "country-name", "Country"),
    ];

    fn parse(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|(_, token, _)| *token == key)
            .map(|(part, _, _)| part)
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Contact(BTreeMap<Part, String>);

impl Contact {
    pub(super) fn value(&self, part: Part) -> &str {
        self.0.get(&part).map_or("", String::as_str)
    }

    fn full_name(&self) -> String {
        if let Some(name) = self.0.get(&Part::Name) {
            return name.clone();
        }
        [Part::GivenName, Part::FamilyName]
            .into_iter()
            .filter_map(|part| self.0.get(&part).map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn title(&self) -> String {
        let name = self.full_name();
        if name.is_empty() {
            self.0.values().next().cloned().unwrap_or_default()
        } else {
            name
        }
    }

    fn suggestion(&self, key: &str, prefix: &str, parts: &[String]) -> Option<Suggestion> {
        let full_name = self.full_name();
        let mut values = BTreeMap::new();
        let mut labels = Vec::new();
        for (part, token, label) in Part::ALL {
            let value = if part == Part::Name {
                &full_name
            } else {
                self.value(part)
            };
            if !value.is_empty() && parts.iter().any(|s| s == token) {
                values.insert(token.to_owned(), value.to_owned());
                labels.push(label);
            }
        }
        let focused = values.get(key)?;
        if !focused.to_lowercase().starts_with(prefix) {
            return None;
        }
        let title = self.title();
        let detail = if title == *focused {
            labels.join(", ")
        } else {
            format!("{focused} · {}", labels.join(", "))
        };
        Some(Suggestion {
            title: format!("Fill {title}"),
            detail,
            values,
        })
    }
}

fn valid_origin(origin: &str) -> bool {
    origin.len() <= 512 && WebOrigin::parse(origin).is_some_and(|o| o.as_str() == origin)
}

fn allowed_key(key: &str) -> bool {
    const SENSITIVE: &str = "pass pwd username userid login signin webauthn otp onetime pin
        secret token key auth verif captcha security card credit debit payment cvc cvv csc
        expiry expiration iban bank routing account ssn socialsecurity taxid nationalid
        identity birth bday recovery mnemonic seedphrase code number";
    let Some(field) = key.strip_prefix("field:") else {
        return Part::parse(key).is_some();
    };
    if field.is_empty()
        || field.len() > 64
        || !field
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return false;
    }
    let compact = field.replace('-', "");
    let field = compact
        .strip_prefix("shipping")
        .or_else(|| compact.strip_prefix("billing"))
        .unwrap_or(&compact);
    !field.is_empty()
        && !["cc", "pan", "user", "uid", "dob"]
            .iter()
            .any(|word| field.starts_with(word))
        && !SENSITIVE
            .split_ascii_whitespace()
            .any(|word| field.contains(word))
}

fn allowed_value(key: &str, value: &str) -> bool {
    if value.trim().is_empty()
        || value.encode_utf16().nth(MAX_VALUE).is_some()
        || value.contains(char::is_control)
        || value.contains(['\u{2028}', '\u{2029}'])
    {
        return false;
    }
    let digits = value.chars().filter(|c| c.is_numeric()).count();
    if digits >= 3
        && value
            .chars()
            .all(|c| c.is_numeric() || c.is_whitespace() || "-.()+/".contains(c))
    {
        return match key {
            "tel" => (7..=if value.starts_with('+') { 15 } else { 12 }).contains(&digits),
            "postal-code" => digits <= 10,
            _ => false,
        };
    }
    let lower = value.to_ascii_lowercase();
    !["bearer ", "private key", "-----begin"]
        .iter()
        .any(|pattern| lower.contains(pattern))
        && !lower.match_indices([':', '=']).any(|(i, _)| {
            [
                "password", "secret", "token", "apikey", "api_key", "api-key",
            ]
            .iter()
            .any(|word| lower[..i].trim_end().ends_with(word))
        })
        && !value
            .split(|c: char| !c.is_ascii_alphanumeric() && !"-_+/".contains(c))
            .any(|s| s.len() >= 24)
}

impl Forms {
    pub(crate) fn load(dir: &Path) -> Self {
        let mut forms = local::load::<Self>(dir, FILE).unwrap_or_else(|_| Self {
            enabled: false,
            recover: true,
            ..Self::default()
        });
        forms.history.retain(|site| valid_origin(&site.origin));
        forms.history.truncate(MAX_SITES);
        for site in &mut forms.history {
            site.entries
                .retain(|(key, value)| allowed_key(key) && allowed_value(key, value));
            site.entries.truncate(MAX_ENTRIES);
        }
        for contact in &mut forms.contacts {
            for (part, token, _) in Part::ALL {
                if !allowed_value(token, contact.value(part)) {
                    contact.0.remove(&part);
                }
            }
        }
        forms.contacts.retain(|contact| !contact.0.is_empty());
        forms
    }

    fn save(&mut self, dir: &Path, next: Self) -> Result<()> {
        local::save(dir, FILE, self.recover, Some(&next))
            .context("Could not save form settings.")?;
        *self = next;
        self.recover = false;
        Ok(())
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn history_len(&self) -> usize {
        self.history.iter().map(|site| site.entries.len()).sum()
    }

    pub(super) fn toggle(&mut self, dir: &Path) -> Result<()> {
        self.save(
            dir,
            Self {
                enabled: !self.enabled,
                ..self.clone()
            },
        )
    }

    pub(super) fn clear(&mut self, dir: &Path) -> Result<()> {
        self.save(
            dir,
            Self {
                enabled: self.enabled,
                contacts: self.contacts.clone(),
                ..Self::default()
            },
        )
    }

    pub(super) fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    pub(super) fn save_contact(
        &mut self,
        dir: &Path,
        index: Option<usize>,
        fields: impl Iterator<Item = (Part, String)>,
    ) -> Result<()> {
        let contact = Contact(fields.filter(|(_, value)| !value.is_empty()).collect());
        ensure!(!contact.0.is_empty(), "Enter at least one contact detail.");
        for (part, token, label) in Part::ALL {
            if let Some(value) = contact.0.get(&part) {
                ensure!(
                    allowed_value(token, value),
                    "Check the {label} field for long text or sensitive numbers."
                );
            }
        }
        let mut next = self.clone();
        if let Some(i) = index {
            next.contacts[i] = contact;
        } else {
            next.contacts.push(contact);
        }
        self.save(dir, next)
    }

    pub(super) fn delete_contact(&mut self, dir: &Path, index: usize) -> Result<()> {
        let mut next = self.clone();
        next.contacts.remove(index);
        self.save(dir, next)
    }

    pub(crate) fn remember(
        &mut self,
        dir: &Path,
        origin: &str,
        entries: Vec<FormEntry>,
    ) -> Result<()> {
        let mut next = self.clone();
        if next.record(origin, entries) {
            self.save(dir, next)?;
        }
        Ok(())
    }

    fn record(&mut self, origin: &str, entries: Vec<FormEntry>) -> bool {
        if !self.enabled || !valid_origin(origin) {
            return false;
        }
        let mut entries = entries
            .into_iter()
            .take(MAX_ENTRIES)
            .filter_map(|e| {
                if !allowed_key(&e.key) || !allowed_value(&e.key, &e.value) {
                    return None;
                }
                Some((e.key, e.value.trim().to_owned()))
            })
            .peekable();
        if entries.peek().is_none() {
            return false;
        }
        let mut site = match self.history.iter().position(|site| site.origin == origin) {
            Some(i) => self.history.remove(i),
            None => Site {
                origin: origin.to_owned(),
                entries: Vec::new(),
            },
        };
        for (key, value) in entries {
            let folded = value.to_lowercase();
            site.entries
                .retain(|(k, v)| *k != key || v.to_lowercase() != folded);
            site.entries.insert(0, (key, value));
        }
        site.entries.truncate(MAX_ENTRIES);
        self.history.insert(0, site);
        self.history.truncate(MAX_SITES);
        true
    }

    pub(crate) fn suggest(
        &self,
        origin: &str,
        key: &str,
        prefix: &str,
        parts: &[String],
    ) -> Vec<Suggestion> {
        if !valid_origin(origin)
            || !allowed_key(key)
            || prefix.encode_utf16().nth(MAX_VALUE).is_some()
        {
            return Vec::new();
        }
        let prefix = prefix.trim_start().to_lowercase();
        let contacts = self
            .contacts
            .iter()
            .filter_map(|contact| contact.suggestion(key, &prefix, parts));
        let history = self
            .history
            .iter()
            .find(|site| self.enabled && site.origin == origin)
            .into_iter()
            .flat_map(|site| &site.entries)
            .filter(|(k, value)| k == key && value.to_lowercase().starts_with(&prefix))
            .map(|(_, value)| Suggestion {
                title: value.clone(),
                detail: "Form history".into(),
                values: BTreeMap::from([(key.to_owned(), value.clone())]),
            });
        contacts.chain(history).take(8).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = "https://example.test";
    const KEY: &str = "field:destination";

    fn entry(key: &str, value: &str) -> FormEntry {
        FormEntry {
            key: key.to_owned(),
            value: value.to_owned(),
        }
    }

    #[test]
    fn history_matches_one_origin_and_field_by_prefix_in_recent_order() {
        let mut forms = Forms::default();
        for value in ["paris", "Palo Alto", "Nice", " Paris "] {
            forms.record(SITE, vec![entry(KEY, value)]);
        }
        let rows = forms.suggest(SITE, KEY, "pA", &["name".into()]);
        assert_eq!(
            rows.iter()
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>(),
            ["Paris", "Palo Alto"]
        );
        assert_eq!(
            rows[0].values,
            BTreeMap::from([(KEY.into(), "Paris".into())])
        );
        assert!(forms.suggest(SITE, KEY, "aris", &[]).is_empty());
        assert!(forms.suggest(SITE, "field:departure", "", &[]).is_empty());
        for origin in [
            "https://example.test:8443",
            "http://example.test",
            "https://sub.example.test",
        ] {
            assert!(forms.suggest(origin, KEY, "pa", &[]).is_empty());
        }
    }

    #[test]
    fn oldest_values_and_sites_expire_first() {
        let mut forms = Forms::default();
        forms.record(SITE, vec![entry(KEY, "old")]);
        for i in 0..MAX_ENTRIES {
            forms.record(SITE, vec![entry(KEY, &format!("new {i}"))]);
        }
        assert!(forms.suggest(SITE, KEY, "old", &[]).is_empty());
        assert!(!forms.suggest(SITE, KEY, "new", &[]).is_empty());
        for i in 0..MAX_SITES {
            forms.record(&format!("https://site{i}.test"), vec![entry(KEY, "other")]);
        }
        assert!(forms.suggest(SITE, KEY, "new", &[]).is_empty());
    }

    #[test]
    fn ignores_sensitive_submissions_before_storage() {
        let mut forms = Forms::default();
        for key in [
            "password",
            "cc-number",
            "field:one-time-code",
            "field:security-pin",
            "field:ssn",
            "field:api-key",
            "field:cvv",
            "field:credit-card",
        ] {
            assert!(!forms.record(SITE, vec![entry(key, "private")]));
        }
        for value in [
            "   ",
            "123456",
            "123-45-6789",
            "4111 1111 1111 1111",
            "token=abc",
            "Bearer abc",
            "bad\nline",
        ] {
            assert!(!forms.record(SITE, vec![entry(KEY, value)]));
        }
        assert!(!forms.record("file:///tmp", vec![entry(KEY, "Paris")]));
        assert!(!forms.record(SITE, vec![entry("tel", "4111111111111111")]));
        assert!(forms.record(
            SITE,
            vec![
                entry("tel", "+33 1 23 45 67 89"),
                entry("postal-code", "75001")
            ]
        ));
        assert_eq!(
            forms.suggest(SITE, "postal-code", "75", &[])[0].title,
            "75001"
        );
        assert_eq!(
            forms.suggest(SITE, "tel", "+33", &[])[0].title,
            "+33 1 23 45 67 89"
        );
    }

    #[test]
    fn clearing_and_disabling_history_leave_saved_contacts_available() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        let mut forms = Forms::load(dir);
        forms.remember(dir, SITE, vec![entry(KEY, "Merida")])?;
        forms.save_contact(
            dir,
            None,
            [
                (Part::GivenName, "Ada".into()),
                (Part::FamilyName, "Lovelace".into()),
            ]
            .into_iter(),
        )?;
        let mut forms = Forms::load(dir);
        assert_eq!(forms.suggest(SITE, KEY, "me", &[])[0].title, "Merida");
        forms.toggle(dir)?;
        assert!(Forms::load(dir).suggest(SITE, KEY, "me", &[]).is_empty());
        forms.clear(dir)?;
        forms.toggle(dir)?;
        let mut forms = Forms::load(dir);
        assert!(forms.suggest(SITE, KEY, "me", &[]).is_empty());
        let parts = ["name".to_owned()];
        assert_eq!(
            forms.suggest(SITE, "name", "ada", &parts)[0].values["name"],
            "Ada Lovelace"
        );
        forms.save_contact(dir, Some(0), [(Part::Name, "Grace".into())].into_iter())?;
        assert_eq!(
            Forms::load(dir).suggest(SITE, "name", "", &parts)[0].values["name"],
            "Grace"
        );
        forms.delete_contact(dir, 0)?;
        assert!(
            Forms::load(dir)
                .suggest(SITE, "name", "", &parts)
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn contacts_match_the_focused_part_and_only_offer_eligible_fields() {
        let mut forms = Forms::default();
        forms.record(SITE, vec![entry("name", "Emily")]);
        forms.enabled = false;
        assert!(!forms.record(SITE, vec![entry("name", "Edward")]));
        forms.contacts.push(Contact(BTreeMap::from([
            (Part::Name, "Élodie".into()),
            (Part::Email, "elodie@example.test".into()),
            (Part::Tel, "+33 1 23 45 67 89".into()),
        ])));
        let saved = serde_json::to_vec(&forms).unwrap();
        let forms: Forms = serde_json::from_slice(&saved).unwrap();
        let parts = ["name", "name", "email", "cc-number"].map(str::to_owned);
        let rows = forms.suggest(SITE, "name", "", &parts);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].values,
            BTreeMap::from([
                ("name".into(), "Élodie".into()),
                ("email".into(), "elodie@example.test".into()),
            ])
        );
        assert_eq!(
            forms
                .suggest("https://other.test", "name", "él", &parts)
                .len(),
            1
        );
        assert!(forms.suggest(SITE, "name", "Em", &parts).is_empty());
        assert!(forms.suggest(SITE, "tel", "", &parts).is_empty());
        assert!(forms.suggest(SITE, KEY, "", &parts).is_empty());
    }
}
