use std::collections::HashSet;

use url::Url;

use crate::address::web_url;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetscapeBookmark {
    pub url: Url,
    pub title: String,
    pub folder: Option<String>,
    pub added_at: Option<i64>,
}

#[derive(Default)]
struct FolderNode {
    name: String,
    bookmarks: Vec<NetscapeBookmark>,
    children: Vec<FolderNode>,
}

impl FolderNode {
    fn child_mut(&mut self, name: &str) -> &mut FolderNode {
        if let Some(index) = self.children.iter().position(|c| c.name == name) {
            return &mut self.children[index];
        }
        self.children.push(FolderNode {
            name: name.to_owned(),
            bookmarks: Vec::new(),
            children: Vec::new(),
        });
        self.children.last_mut().expect("just pushed child")
    }
}

pub fn export_netscape_html(bookmarks: &[NetscapeBookmark]) -> String {
    let mut root = FolderNode::default();
    for bm in bookmarks {
        let mut target = &mut root;
        if let Some(folder) = bm.folder.as_deref() {
            for segment in folder.split(" › ").map(str::trim).filter(|s| !s.is_empty()) {
                target = target.child_mut(segment);
            }
        }
        target.bookmarks.push(bm.clone());
    }

    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <!-- This is an automatically generated file.\n\
              It will be read and overwritten.\n\
              DO NOT EDIT! -->\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n\
         <H1>Bookmarks</H1>\n\
         <DL><p>\n",
    );
    write_folder_contents(&root, 1, &mut out);
    out.push_str("</DL><p>\n");
    out
}

fn write_folder_contents(node: &FolderNode, depth: usize, out: &mut String) {
    let indent = "    ".repeat(depth);
    for bm in &node.bookmarks {
        out.push_str(&indent);
        out.push_str("<DT><A HREF=\"");
        push_escaped(out, bm.url.as_str());
        out.push('"');
        if let Some(added_ms) = bm.added_at.filter(|&ms| ms > 0) {
            let secs = added_ms / 1000;
            out.push_str(&format!(" ADD_DATE=\"{secs}\""));
        }
        out.push('>');
        let label = if bm.title.trim().is_empty() {
            bm.url.as_str()
        } else {
            bm.title.as_str()
        };
        push_escaped(out, label);
        out.push_str("</A>\n");
    }
    for child in &node.children {
        out.push_str(&indent);
        out.push_str("<DT><H3>");
        push_escaped(out, &child.name);
        out.push_str("</H3>\n");
        out.push_str(&indent);
        out.push_str("<DL><p>\n");
        write_folder_contents(child, depth + 1, out);
        out.push_str(&indent);
        out.push_str("</DL><p>\n");
    }
}

fn push_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

pub fn parse_netscape_html(html: &str) -> Vec<NetscapeBookmark> {
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let mut folder_stack: Vec<String> = Vec::new();
    let mut dl_opened_folder: Vec<bool> = Vec::new();
    let mut pending_folder: Option<String> = None;
    let mut seen: HashSet<Url> = HashSet::new();
    let mut out: Vec<NetscapeBookmark> = Vec::new();

    while i < bytes.len() {
        let Some(rel_lt) = html[i..].find('<') else {
            break;
        };
        let tag_start = i + rel_lt;
        let Some(tag_end) = find_tag_end(html, tag_start + 1) else {
            break;
        };
        let tag_inner = html[tag_start + 1..tag_end].trim();
        i = tag_end + 1;

        if tag_inner.starts_with('!') || tag_inner.starts_with('?') {
            continue;
        }
        let closing = tag_inner.starts_with('/');
        let rest = if closing {
            tag_inner[1..].trim_start()
        } else {
            tag_inner
        };
        let name_end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(rest.len());
        let tag_name = rest[..name_end].to_ascii_lowercase();
        let attrs_str = rest[name_end..].trim();

        match (closing, tag_name.as_str()) {
            (false, "h3") => {
                if let Some((text, next_i)) = read_until_closing_tag(html, i, "h3") {
                    let decoded = decode_entities(text.trim());
                    let trimmed = decoded.trim();
                    if !trimmed.is_empty() {
                        pending_folder = Some(trimmed.to_owned());
                    }
                    i = next_i;
                }
            }
            (false, "dl") => {
                if let Some(folder) = pending_folder.take() {
                    folder_stack.push(folder);
                    dl_opened_folder.push(true);
                } else {
                    dl_opened_folder.push(false);
                }
            }
            (true, "dl") => {
                if dl_opened_folder.pop() == Some(true) {
                    folder_stack.pop();
                }
                pending_folder = None;
            }
            (false, "a") => {
                let attrs = parse_attrs(attrs_str);
                let title = if let Some((text, next_i)) = read_until_closing_tag(html, i, "a") {
                    i = next_i;
                    decode_entities(text.trim())
                } else {
                    String::new()
                };
                let Some(raw_href) = attrs.iter().find(|(k, _)| k == "href").map(|(_, v)| v) else {
                    continue;
                };
                let Ok(url) = web_url(&decode_entities(raw_href)) else {
                    continue;
                };
                if !seen.insert(url.clone()) {
                    continue;
                }
                let added_at = attrs
                    .iter()
                    .find(|(k, _)| k == "add_date")
                    .and_then(|(_, v)| v.trim().parse::<i64>().ok())
                    .filter(|&secs| secs > 0)
                    .map(|secs| secs.saturating_mul(1000));
                let folder = if folder_stack.is_empty() {
                    None
                } else {
                    Some(folder_stack.join(" › "))
                };
                out.push(NetscapeBookmark {
                    url,
                    title: title.trim().to_owned(),
                    folder,
                    added_at,
                });
            }
            _ => {}
        }
    }

    out
}

fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (offset, ch) in html[start..].char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(start + offset),
            None => {}
        }
    }
    None
}

fn read_until_closing_tag<'a>(
    html: &'a str,
    start: usize,
    tag_lower: &str,
) -> Option<(&'a str, usize)> {
    let mut pos = start;
    while let Some(rel_lt) = html[pos..].find('<') {
        let lt = pos + rel_lt;
        let gt = find_tag_end(html, lt + 1)?;
        let inner = html[lt + 1..gt].trim();
        if let Some(rest) = inner.strip_prefix('/') {
            let name = rest.trim().to_ascii_lowercase();
            if name == tag_lower {
                return Some((&html[start..lt], gt + 1));
            }
        }
        pos = gt + 1;
    }
    None
}

fn parse_attrs(input: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = input[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let val_start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                let val = input[val_start..i].to_owned();
                if i < bytes.len() {
                    i += 1;
                }
                attrs.push((name, val));
            } else {
                let val_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                attrs.push((name, input[val_start..i].to_owned()));
            }
        } else if !name.is_empty() {
            attrs.push((name, String::new()));
        }
    }
    attrs
}

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[1..semi];
            if !entity.is_empty() && entity.len() <= 32 && !entity.contains('&') {
                if let Some(ch) = decode_entity(entity) {
                    out.push(ch);
                    rest = &rest[semi + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        return u32::from_str_radix(hex, 16)
            .ok()
            .filter(|&code| code != 0)
            .and_then(char::from_u32);
    }
    if let Some(dec) = entity.strip_prefix('#') {
        return dec
            .parse::<u32>()
            .ok()
            .filter(|&code| code != 0)
            .and_then(char::from_u32);
    }
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00a0}'),
        "ensp" => Some('\u{2002}'),
        "emsp" => Some('\u{2003}'),
        "thinsp" => Some('\u{2009}'),
        "shy" => Some('\u{00ad}'),
        "ndash" => Some('–'),
        "mdash" => Some('—'),
        "hellip" => Some('…'),
        "bull" => Some('•'),
        "middot" => Some('·'),
        "lsaquo" => Some('‹'),
        "rsaquo" => Some('›'),
        "laquo" => Some('«'),
        "raquo" => Some('»'),
        "lsquo" => Some('‘'),
        "rsquo" => Some('’'),
        "sbquo" => Some('‚'),
        "ldquo" => Some('“'),
        "rdquo" => Some('”'),
        "bdquo" => Some('„'),
        "prime" => Some('′'),
        "Prime" => Some('″'),
        "sect" => Some('§'),
        "para" => Some('¶'),
        "dagger" => Some('†'),
        "Dagger" => Some('‡'),
        "copy" => Some('©'),
        "reg" => Some('®'),
        "trade" => Some('™'),
        "deg" => Some('°'),
        "plusmn" => Some('±'),
        "times" => Some('×'),
        "divide" => Some('÷'),
        "frac12" => Some('½'),
        "frac14" => Some('¼'),
        "frac34" => Some('¾'),
        "cent" => Some('¢'),
        "pound" => Some('£'),
        "yen" => Some('¥'),
        "euro" => Some('€'),
        "curren" => Some('¤'),
        "larr" => Some('←'),
        "uarr" => Some('↑'),
        "rarr" => Some('→'),
        "darr" => Some('↓'),
        "harr" => Some('↔'),
        "minus" => Some('−'),
        "ne" => Some('≠'),
        "le" => Some('≤'),
        "ge" => Some('≥'),
        "infin" => Some('∞'),
        "agrave" => Some('à'),
        "aacute" => Some('á'),
        "acirc" => Some('â'),
        "auml" => Some('ä'),
        "aring" => Some('å'),
        "aelig" => Some('æ'),
        "ccedil" => Some('ç'),
        "egrave" => Some('è'),
        "eacute" => Some('é'),
        "ecirc" => Some('ê'),
        "euml" => Some('ë'),
        "igrave" => Some('ì'),
        "iacute" => Some('í'),
        "icirc" => Some('î'),
        "iuml" => Some('ï'),
        "ntilde" => Some('ñ'),
        "ograve" => Some('ò'),
        "oacute" => Some('ó'),
        "ocirc" => Some('ô'),
        "ouml" => Some('ö'),
        "oslash" => Some('ø'),
        "ugrave" => Some('ù'),
        "uacute" => Some('ú'),
        "ucirc" => Some('û'),
        "uuml" => Some('ü'),
        "szlig" => Some('ß'),
        "Agrave" => Some('À'),
        "Aacute" => Some('Á'),
        "Auml" => Some('Ä'),
        "Ccedil" => Some('Ç'),
        "Egrave" => Some('È'),
        "Eacute" => Some('É'),
        "Ntilde" => Some('Ñ'),
        "Ouml" => Some('Ö'),
        "Uuml" => Some('Ü'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netscape_html_round_trips_hierarchy_titles_and_add_dates() {
        let input = vec![
            NetscapeBookmark {
                url: Url::parse("https://example.org/").unwrap(),
                title: "Top & Root".into(),
                folder: None,
                added_at: Some(1_700_000_000_000),
            },
            NetscapeBookmark {
                url: Url::parse("https://docs.rs/").unwrap(),
                title: "Docs <Rust>".into(),
                folder: Some("Work › Rust".into()),
                added_at: Some(1_700_001_000_000),
            },
            NetscapeBookmark {
                url: Url::parse("https://servo.org/").unwrap(),
                title: "Servo".into(),
                folder: Some("Work".into()),
                added_at: None,
            },
        ];

        let html = export_netscape_html(&input);
        assert!(html.starts_with("<!DOCTYPE NETSCAPE-Bookmark-file-1>"));
        assert!(html.contains("ADD_DATE=\"1700000000\""));
        assert!(html.contains("Top &amp; Root"));
        assert!(html.contains("Docs &lt;Rust&gt;"));

        let parsed = parse_netscape_html(&html);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], input[0]);
        assert_eq!(parsed[1], input[2]);
        assert_eq!(parsed[2], input[1]);
    }

    #[test]
    fn parser_handles_firefox_chrome_html_and_skips_non_web_urls() {
        let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
  <DT><H3 ADD_DATE="1600000000" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks Toolbar</H3>
  <DL><p>
    <DT><A HREF="https://mozilla.org/" ADD_DATE="1600000010">Mozilla &amp; Co</A>
    <DT><A HREF="javascript:void(0)">Bookmarklet</A>
    <DT><A HREF="place:sort=8">Smart Folder</A>
    <DT><H3>Nested</H3>
    <DL><p>
      <DT><A HREF="https://rust-lang.org/" ADD_DATE="1600000020">Rust &#39;Lang&#39;</A>
      <DT><A HREF="https://mozilla.org/">Duplicate</A>
    </DL><p>
  </DL><p>
</DL><p>"#;
        let parsed = parse_netscape_html(html);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].url.as_str(), "https://mozilla.org/");
        assert_eq!(parsed[0].title, "Mozilla & Co");
        assert_eq!(parsed[0].folder.as_deref(), Some("Bookmarks Toolbar"));
        assert_eq!(parsed[0].added_at, Some(1_600_000_010_000));
        assert_eq!(parsed[1].url.as_str(), "https://rust-lang.org/");
        assert_eq!(parsed[1].title, "Rust 'Lang'");
        assert_eq!(
            parsed[1].folder.as_deref(),
            Some("Bookmarks Toolbar › Nested")
        );
    }

    #[test]
    fn decode_entities_handles_common_named_and_numeric_entities() {
        assert_eq!(
            decode_entities("&copy;&reg;&trade;&nbsp;&mdash;&ndash;&hellip;"),
            "©®™\u{00a0}—–…"
        );
        assert_eq!(
            decode_entities("&laquo;&lsquo;hi&rsquo;&raquo; &ldquo;ok&rdquo; &apos;x&apos;"),
            "«‘hi’» “ok” 'x'"
        );
        assert_eq!(
            decode_entities("A & B &#169; &#x2014; &#X00A9; &#0; &unknown;"),
            "A & B © — © &#0; &unknown;"
        );
    }
}
