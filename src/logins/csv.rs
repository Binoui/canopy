use std::{collections::HashMap, fmt, io::Write};

use url::Url;
use zeroize::{Zeroize, Zeroizing};

use super::{rank::Row, LoginsError};
use crate::{address::WebOrigin, secret::Secret};

const HEADER: &[u8] = b"name,url,username,password,note\r\n";

pub const MAX_CSV_IMPORT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CsvConflictPolicy {
    Skip,
    Overwrite,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CsvImportPreview {
    pub total_rows: usize,
    pub new_count: usize,
    pub conflict_count: usize,
    pub skipped_invalid: usize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CsvImportOutcome {
    pub added: usize,
    pub updated: usize,
    pub skipped_conflicts: usize,
    pub skipped_invalid: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CsvImportError {
    TooLarge,
    EmptyFile,
    InvalidUtf8,
    MalformedCsv { line: usize },
    MissingColumns,
    Vault(LoginsError),
}

impl fmt::Display for CsvImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "The CSV file exceeds the 16 MB import limit."),
            Self::EmptyFile => write!(f, "The CSV file is empty."),
            Self::InvalidUtf8 => write!(f, "The CSV file is not valid UTF-8 text."),
            Self::MalformedCsv { line } => write!(f, "Malformed CSV syntax at line {line}."),
            Self::MissingColumns => {
                write!(
                    f,
                    "The CSV header must include url, username, and password columns."
                )
            }
            Self::Vault(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for CsvImportError {}

impl From<LoginsError> for CsvImportError {
    fn from(value: LoginsError) -> Self {
        Self::Vault(value)
    }
}

pub(crate) struct ParsedCsvRow {
    pub(crate) origin: WebOrigin,
    pub(crate) username: String,
    pub(crate) password: Secret,
}

pub(crate) struct ParsedCsv {
    pub(crate) rows: Vec<ParsedCsvRow>,
    pub(crate) skipped_invalid: usize,
}

pub(crate) fn parse(input: &[u8]) -> Result<ParsedCsv, CsvImportError> {
    if input.len() > MAX_CSV_IMPORT_BYTES {
        return Err(CsvImportError::TooLarge);
    }
    let text = std::str::from_utf8(input).map_err(|_| CsvImportError::InvalidUtf8)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = parse_records(text)?;
    let Some(header) = records.first() else {
        return Err(CsvImportError::EmptyFile);
    };
    let (url_col, username_col, password_col) = map_columns(header)?;

    let mut rows: Vec<ParsedCsvRow> = Vec::new();
    let mut seen: HashMap<(WebOrigin, String), usize> = HashMap::new();
    let mut skipped_invalid = 0usize;

    for record in records.iter_mut().skip(1) {
        if record.iter().all(|field| field.is_empty()) {
            continue;
        }
        let origin = record.get(url_col).and_then(|raw| parse_csv_origin(raw));
        let username = record.get(username_col).cloned().unwrap_or_default();
        let raw_password = record
            .get_mut(password_col)
            .map(std::mem::take)
            .unwrap_or_default();

        let Some(origin) = origin else {
            let mut pw = raw_password;
            pw.zeroize();
            skipped_invalid += 1;
            continue;
        };
        if raw_password.is_empty() {
            skipped_invalid += 1;
            continue;
        }
        let password = Secret::new(raw_password);
        let key = (origin.clone(), username.clone());
        if let Some(&index) = seen.get(&key) {
            rows[index].password = password;
            skipped_invalid += 1;
        } else {
            seen.insert(key, rows.len());
            rows.push(ParsedCsvRow {
                origin,
                username,
                password,
            });
        }
    }

    for record in &mut records {
        for field in record {
            field.zeroize();
        }
    }

    Ok(ParsedCsv {
        rows,
        skipped_invalid,
    })
}

fn map_columns(header: &[String]) -> Result<(usize, usize, usize), CsvImportError> {
    let mut url_col = None;
    let mut username_col = None;
    let mut password_col = None;

    for (index, raw) in header.iter().enumerate() {
        let name = raw.trim().to_ascii_lowercase();
        if url_col.is_none()
            && matches!(
                name.as_str(),
                "url" | "origin" | "website" | "login_uri" | "uri" | "hostname"
            )
        {
            url_col = Some(index);
        } else if username_col.is_none()
            && matches!(
                name.as_str(),
                "username" | "user" | "login_username" | "email" | "login"
            )
        {
            username_col = Some(index);
        } else if password_col.is_none()
            && matches!(name.as_str(), "password" | "pass" | "login_password")
        {
            password_col = Some(index);
        }
    }

    match (url_col, username_col, password_col) {
        (Some(u), Some(n), Some(p)) => Ok((u, n, p)),
        _ => Err(CsvImportError::MissingColumns),
    }
}

fn parse_csv_origin(raw: &str) -> Option<WebOrigin> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = Url::parse(trimmed).ok().or_else(|| {
        (!trimmed.contains("://"))
            .then(|| Url::parse(&format!("https://{trimmed}")).ok())
            .flatten()
    })?;
    WebOrigin::of(&parsed)
}

fn parse_records(input: &str) -> Result<Vec<Vec<String>>, CsvImportError> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut chars = input.chars().peekable();
    let mut in_quotes = false;
    let mut at_field_start = true;
    let mut line = 1usize;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                    match chars.peek() {
                        Some(&',') => {
                            chars.next();
                            record.push(std::mem::take(&mut field));
                            at_field_start = true;
                        }
                        Some(&'\r') => {
                            chars.next();
                            if chars.peek() == Some(&'\n') {
                                chars.next();
                            }
                            record.push(std::mem::take(&mut field));
                            records.push(std::mem::take(&mut record));
                            at_field_start = true;
                            line += 1;
                        }
                        Some(&'\n') => {
                            chars.next();
                            record.push(std::mem::take(&mut field));
                            records.push(std::mem::take(&mut record));
                            at_field_start = true;
                            line += 1;
                        }
                        None => {
                            record.push(std::mem::take(&mut field));
                            records.push(std::mem::take(&mut record));
                            at_field_start = true;
                        }
                        Some(_) => return Err(CsvImportError::MalformedCsv { line }),
                    }
                }
            } else {
                if ch == '\n' {
                    line += 1;
                }
                field.push(ch);
            }
        } else if ch == '"' && at_field_start {
            in_quotes = true;
            at_field_start = false;
        } else if ch == '"' {
            return Err(CsvImportError::MalformedCsv { line });
        } else if ch == ',' {
            record.push(std::mem::take(&mut field));
            at_field_start = true;
        } else if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            record.push(std::mem::take(&mut field));
            records.push(std::mem::take(&mut record));
            at_field_start = true;
            line += 1;
        } else if ch == '\n' {
            record.push(std::mem::take(&mut field));
            records.push(std::mem::take(&mut record));
            at_field_start = true;
            line += 1;
        } else {
            field.push(ch);
            at_field_start = false;
        }
    }

    if in_quotes {
        return Err(CsvImportError::MalformedCsv { line });
    }
    if !at_field_start || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    Ok(records)
}

pub(crate) fn write<F>(
    rows: &[Row],
    mut secret_of: F,
    out: &mut dyn Write,
) -> Result<usize, LoginsError>
where
    F: FnMut(&Row) -> Result<Secret, LoginsError>,
{
    out.write_all(HEADER).map_err(|_| LoginsError::Storage)?;
    for row in rows {
        let password = secret_of(row)?;
        let site = site_name(row.origin.as_str());
        let capacity = quoted_bound(&site)
            + quoted_bound(row.origin.as_str())
            + quoted_bound(&row.username)
            + quoted_bound(password.expose())
            + 6;
        let mut line = Zeroizing::new(Vec::with_capacity(capacity));
        push_field(&mut line, &site);
        line.push(b',');
        push_field(&mut line, row.origin.as_str());
        line.push(b',');
        push_field(&mut line, &row.username);
        line.push(b',');
        push_field(&mut line, password.expose());
        line.extend_from_slice(b",\r\n");
        out.write_all(&line).map_err(|_| LoginsError::Storage)?;
    }
    Ok(rows.len())
}

fn site_name(origin: &str) -> String {
    Url::parse(origin)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| origin.to_owned())
}

fn quoted_bound(value: &str) -> usize {
    value.len() * 2 + 2
}

fn push_field(buf: &mut Vec<u8>, value: &str) {
    let needs_quotes = value
        .as_bytes()
        .iter()
        .any(|b| matches!(b, b',' | b'"' | b'\r' | b'\n'));
    if !needs_quotes {
        buf.extend_from_slice(value.as_bytes());
        return;
    }
    buf.push(b'"');
    for &byte in value.as_bytes() {
        if byte == b'"' {
            buf.push(b'"');
        }
        buf.push(byte);
    }
    buf.push(b'"');
}
