use std::{fmt, io::Write};

use url::Url;
use zeroize::{Zeroize, Zeroizing};

use super::{rank::Row, LoginsError};
use crate::{address::WebOrigin, secret::Secret};

const HEADER: &[u8] = b"name,url,username,password,note\r\n";

pub const MAX_CSV_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_CSV_IMPORT_COLUMNS: usize = 256;
pub const MAX_CSV_IMPORT_ROWS: usize = 50_000;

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
    TooManyColumns { line: usize },
    TooManyRows,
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
            Self::TooManyColumns { line } => write!(
                f,
                "The CSV file has too many columns at line {line} (limit {MAX_CSV_IMPORT_COLUMNS})."
            ),
            Self::TooManyRows => write!(
                f,
                "The CSV file exceeds the {MAX_CSV_IMPORT_ROWS}-row import limit."
            ),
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

    let mut reader = CsvRecordReader::new(text);
    let mut fields = Vec::new();
    if !reader.next_record(&mut fields)? {
        return Err(CsvImportError::EmptyFile);
    }
    let columns = map_columns(&fields);
    zeroize_fields(&mut fields);
    let (url_col, username_col, password_col) = columns?;
    let required_cols = url_col.max(username_col).max(password_col) + 1;

    let mut rows: Vec<ParsedCsvRow> = Vec::new();
    let mut skipped_invalid = 0usize;
    let mut data_rows = 0usize;

    loop {
        let has_record = match reader.next_record(&mut fields) {
            Ok(has_record) => has_record,
            Err(err) => {
                zeroize_fields(&mut fields);
                return Err(err);
            }
        };
        if !has_record {
            break;
        }
        if fields.iter().all(|field| field.is_empty()) {
            zeroize_fields(&mut fields);
            continue;
        }
        data_rows += 1;
        if data_rows > MAX_CSV_IMPORT_ROWS {
            zeroize_fields(&mut fields);
            return Err(CsvImportError::TooManyRows);
        }
        if fields.len() < required_cols {
            zeroize_fields(&mut fields);
            skipped_invalid += 1;
            continue;
        }

        let origin = parse_csv_origin(&fields[url_col]);
        let mut username = std::mem::take(&mut fields[username_col]);
        let mut raw_password = std::mem::take(&mut fields[password_col]);
        zeroize_fields(&mut fields);

        let Some(origin) = origin else {
            username.zeroize();
            raw_password.zeroize();
            skipped_invalid += 1;
            continue;
        };
        if raw_password.is_empty() {
            username.zeroize();
            skipped_invalid += 1;
            continue;
        }
        rows.push(ParsedCsvRow {
            origin,
            username,
            password: Secret::new(raw_password),
        });
    }

    Ok(ParsedCsv {
        rows,
        skipped_invalid,
    })
}

fn zeroize_fields(fields: &mut Vec<String>) {
    for field in fields.iter_mut() {
        field.zeroize();
    }
    fields.clear();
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

struct CsvRecordReader<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
}

impl<'a> CsvRecordReader<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            chars: input.chars().peekable(),
            line: 1,
        }
    }

    fn next_record(&mut self, record: &mut Vec<String>) -> Result<bool, CsvImportError> {
        zeroize_fields(record);
        if self.chars.peek().is_none() {
            return Ok(false);
        }
        let mut field = String::new();
        let mut in_quotes = false;
        let mut at_field_start = true;

        let push_field = |record: &mut Vec<String>,
                          field: &mut String,
                          line: usize|
         -> Result<(), CsvImportError> {
            if record.len() >= MAX_CSV_IMPORT_COLUMNS {
                field.zeroize();
                zeroize_fields(record);
                return Err(CsvImportError::TooManyColumns { line });
            }
            record.push(std::mem::take(field));
            Ok(())
        };

        while let Some(ch) = self.chars.next() {
            if in_quotes {
                if ch == '"' {
                    if self.chars.peek() == Some(&'"') {
                        self.chars.next();
                        field.push('"');
                    } else {
                        in_quotes = false;
                        match self.chars.peek() {
                            Some(&',') => {
                                self.chars.next();
                                push_field(record, &mut field, self.line)?;
                                at_field_start = true;
                            }
                            Some(&'\r') => {
                                self.chars.next();
                                if self.chars.peek() == Some(&'\n') {
                                    self.chars.next();
                                }
                                push_field(record, &mut field, self.line)?;
                                self.line += 1;
                                return Ok(true);
                            }
                            Some(&'\n') => {
                                self.chars.next();
                                push_field(record, &mut field, self.line)?;
                                self.line += 1;
                                return Ok(true);
                            }
                            None => {
                                push_field(record, &mut field, self.line)?;
                                return Ok(true);
                            }
                            Some(_) => {
                                field.zeroize();
                                zeroize_fields(record);
                                return Err(CsvImportError::MalformedCsv { line: self.line });
                            }
                        }
                    }
                } else {
                    if ch == '\n' {
                        self.line += 1;
                    }
                    field.push(ch);
                }
            } else if ch == '"' && at_field_start {
                in_quotes = true;
                at_field_start = false;
            } else if ch == '"' {
                field.zeroize();
                zeroize_fields(record);
                return Err(CsvImportError::MalformedCsv { line: self.line });
            } else if ch == ',' {
                push_field(record, &mut field, self.line)?;
                at_field_start = true;
            } else if ch == '\r' {
                if self.chars.peek() == Some(&'\n') {
                    self.chars.next();
                }
                push_field(record, &mut field, self.line)?;
                self.line += 1;
                return Ok(true);
            } else if ch == '\n' {
                push_field(record, &mut field, self.line)?;
                self.line += 1;
                return Ok(true);
            } else {
                field.push(ch);
                at_field_start = false;
            }
        }

        if in_quotes {
            field.zeroize();
            zeroize_fields(record);
            return Err(CsvImportError::MalformedCsv { line: self.line });
        }
        push_field(record, &mut field, self.line)?;
        Ok(true)
    }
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
