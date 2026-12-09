use std::io::Write;

use url::Url;
use zeroize::Zeroizing;

use super::{rank::Row, LoginsError};
use crate::secret::Secret;

const HEADER: &[u8] = b"name,url,username,password,note\r\n";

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
