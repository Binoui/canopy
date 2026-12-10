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

const HTML4_ENTITIES: &[(&str, char)] = &[
    ("AElig", '\u{00c6}'),
    ("Aacute", '\u{00c1}'),
    ("Acirc", '\u{00c2}'),
    ("Agrave", '\u{00c0}'),
    ("Alpha", '\u{0391}'),
    ("Aring", '\u{00c5}'),
    ("Atilde", '\u{00c3}'),
    ("Auml", '\u{00c4}'),
    ("Beta", '\u{0392}'),
    ("Ccedil", '\u{00c7}'),
    ("Chi", '\u{03a7}'),
    ("Dagger", '\u{2021}'),
    ("Delta", '\u{0394}'),
    ("ETH", '\u{00d0}'),
    ("Eacute", '\u{00c9}'),
    ("Ecirc", '\u{00ca}'),
    ("Egrave", '\u{00c8}'),
    ("Epsilon", '\u{0395}'),
    ("Eta", '\u{0397}'),
    ("Euml", '\u{00cb}'),
    ("Gamma", '\u{0393}'),
    ("Iacute", '\u{00cd}'),
    ("Icirc", '\u{00ce}'),
    ("Igrave", '\u{00cc}'),
    ("Iota", '\u{0399}'),
    ("Iuml", '\u{00cf}'),
    ("Kappa", '\u{039a}'),
    ("Lambda", '\u{039b}'),
    ("Mu", '\u{039c}'),
    ("Ntilde", '\u{00d1}'),
    ("Nu", '\u{039d}'),
    ("OElig", '\u{0152}'),
    ("Oacute", '\u{00d3}'),
    ("Ocirc", '\u{00d4}'),
    ("Ograve", '\u{00d2}'),
    ("Omega", '\u{03a9}'),
    ("Omicron", '\u{039f}'),
    ("Oslash", '\u{00d8}'),
    ("Otilde", '\u{00d5}'),
    ("Ouml", '\u{00d6}'),
    ("Phi", '\u{03a6}'),
    ("Pi", '\u{03a0}'),
    ("Prime", '\u{2033}'),
    ("Psi", '\u{03a8}'),
    ("Rho", '\u{03a1}'),
    ("Scaron", '\u{0160}'),
    ("Sigma", '\u{03a3}'),
    ("THORN", '\u{00de}'),
    ("Tau", '\u{03a4}'),
    ("Theta", '\u{0398}'),
    ("Uacute", '\u{00da}'),
    ("Ucirc", '\u{00db}'),
    ("Ugrave", '\u{00d9}'),
    ("Upsilon", '\u{03a5}'),
    ("Uuml", '\u{00dc}'),
    ("Xi", '\u{039e}'),
    ("Yacute", '\u{00dd}'),
    ("Yuml", '\u{0178}'),
    ("Zeta", '\u{0396}'),
    ("aacute", '\u{00e1}'),
    ("acirc", '\u{00e2}'),
    ("acute", '\u{00b4}'),
    ("aelig", '\u{00e6}'),
    ("agrave", '\u{00e0}'),
    ("alefsym", '\u{2135}'),
    ("alpha", '\u{03b1}'),
    ("amp", '\u{0026}'),
    ("and", '\u{2227}'),
    ("ang", '\u{2220}'),
    ("apos", '\u{0027}'),
    ("aring", '\u{00e5}'),
    ("asymp", '\u{2248}'),
    ("atilde", '\u{00e3}'),
    ("auml", '\u{00e4}'),
    ("bdquo", '\u{201e}'),
    ("beta", '\u{03b2}'),
    ("brvbar", '\u{00a6}'),
    ("bull", '\u{2022}'),
    ("cap", '\u{2229}'),
    ("ccedil", '\u{00e7}'),
    ("cedil", '\u{00b8}'),
    ("cent", '\u{00a2}'),
    ("chi", '\u{03c7}'),
    ("circ", '\u{02c6}'),
    ("clubs", '\u{2663}'),
    ("cong", '\u{2245}'),
    ("copy", '\u{00a9}'),
    ("crarr", '\u{21b5}'),
    ("cup", '\u{222a}'),
    ("curren", '\u{00a4}'),
    ("dArr", '\u{21d3}'),
    ("dagger", '\u{2020}'),
    ("darr", '\u{2193}'),
    ("deg", '\u{00b0}'),
    ("delta", '\u{03b4}'),
    ("diams", '\u{2666}'),
    ("divide", '\u{00f7}'),
    ("eacute", '\u{00e9}'),
    ("ecirc", '\u{00ea}'),
    ("egrave", '\u{00e8}'),
    ("empty", '\u{2205}'),
    ("emsp", '\u{2003}'),
    ("ensp", '\u{2002}'),
    ("epsilon", '\u{03b5}'),
    ("equiv", '\u{2261}'),
    ("eta", '\u{03b7}'),
    ("eth", '\u{00f0}'),
    ("euml", '\u{00eb}'),
    ("euro", '\u{20ac}'),
    ("exist", '\u{2203}'),
    ("fnof", '\u{0192}'),
    ("forall", '\u{2200}'),
    ("frac12", '\u{00bd}'),
    ("frac14", '\u{00bc}'),
    ("frac34", '\u{00be}'),
    ("frasl", '\u{2044}'),
    ("gamma", '\u{03b3}'),
    ("ge", '\u{2265}'),
    ("gt", '\u{003e}'),
    ("hArr", '\u{21d4}'),
    ("harr", '\u{2194}'),
    ("hearts", '\u{2665}'),
    ("hellip", '\u{2026}'),
    ("iacute", '\u{00ed}'),
    ("icirc", '\u{00ee}'),
    ("iexcl", '\u{00a1}'),
    ("igrave", '\u{00ec}'),
    ("image", '\u{2111}'),
    ("infin", '\u{221e}'),
    ("int", '\u{222b}'),
    ("iota", '\u{03b9}'),
    ("iquest", '\u{00bf}'),
    ("isin", '\u{2208}'),
    ("iuml", '\u{00ef}'),
    ("kappa", '\u{03ba}'),
    ("lArr", '\u{21d0}'),
    ("lambda", '\u{03bb}'),
    ("lang", '\u{2329}'),
    ("laquo", '\u{00ab}'),
    ("larr", '\u{2190}'),
    ("lceil", '\u{2308}'),
    ("ldquo", '\u{201c}'),
    ("le", '\u{2264}'),
    ("lfloor", '\u{230a}'),
    ("lowast", '\u{2217}'),
    ("loz", '\u{25ca}'),
    ("lrm", '\u{200e}'),
    ("lsaquo", '\u{2039}'),
    ("lsquo", '\u{2018}'),
    ("lt", '\u{003c}'),
    ("macr", '\u{00af}'),
    ("mdash", '\u{2014}'),
    ("micro", '\u{00b5}'),
    ("middot", '\u{00b7}'),
    ("minus", '\u{2212}'),
    ("mu", '\u{03bc}'),
    ("nabla", '\u{2207}'),
    ("nbsp", '\u{00a0}'),
    ("ndash", '\u{2013}'),
    ("ne", '\u{2260}'),
    ("ni", '\u{220b}'),
    ("not", '\u{00ac}'),
    ("notin", '\u{2209}'),
    ("nsub", '\u{2284}'),
    ("ntilde", '\u{00f1}'),
    ("nu", '\u{03bd}'),
    ("oacute", '\u{00f3}'),
    ("ocirc", '\u{00f4}'),
    ("oelig", '\u{0153}'),
    ("ograve", '\u{00f2}'),
    ("oline", '\u{203e}'),
    ("omega", '\u{03c9}'),
    ("omicron", '\u{03bf}'),
    ("oplus", '\u{2295}'),
    ("or", '\u{2228}'),
    ("ordf", '\u{00aa}'),
    ("ordm", '\u{00ba}'),
    ("oslash", '\u{00f8}'),
    ("otilde", '\u{00f5}'),
    ("otimes", '\u{2297}'),
    ("ouml", '\u{00f6}'),
    ("para", '\u{00b6}'),
    ("part", '\u{2202}'),
    ("permil", '\u{2030}'),
    ("perp", '\u{22a5}'),
    ("phi", '\u{03c6}'),
    ("pi", '\u{03c0}'),
    ("piv", '\u{03d6}'),
    ("plusmn", '\u{00b1}'),
    ("pound", '\u{00a3}'),
    ("prime", '\u{2032}'),
    ("prod", '\u{220f}'),
    ("prop", '\u{221d}'),
    ("psi", '\u{03c8}'),
    ("quot", '\u{0022}'),
    ("rArr", '\u{21d2}'),
    ("radic", '\u{221a}'),
    ("rang", '\u{232a}'),
    ("raquo", '\u{00bb}'),
    ("rarr", '\u{2192}'),
    ("rceil", '\u{2309}'),
    ("rdquo", '\u{201d}'),
    ("real", '\u{211c}'),
    ("reg", '\u{00ae}'),
    ("rfloor", '\u{230b}'),
    ("rho", '\u{03c1}'),
    ("rlm", '\u{200f}'),
    ("rsaquo", '\u{203a}'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201a}'),
    ("scaron", '\u{0161}'),
    ("sdot", '\u{22c5}'),
    ("sect", '\u{00a7}'),
    ("shy", '\u{00ad}'),
    ("sigma", '\u{03c3}'),
    ("sigmaf", '\u{03c2}'),
    ("sim", '\u{223c}'),
    ("spades", '\u{2660}'),
    ("sub", '\u{2282}'),
    ("sube", '\u{2286}'),
    ("sum", '\u{2211}'),
    ("sup", '\u{2283}'),
    ("sup1", '\u{00b9}'),
    ("sup2", '\u{00b2}'),
    ("sup3", '\u{00b3}'),
    ("supe", '\u{2287}'),
    ("szlig", '\u{00df}'),
    ("tau", '\u{03c4}'),
    ("there4", '\u{2234}'),
    ("theta", '\u{03b8}'),
    ("thetasym", '\u{03d1}'),
    ("thinsp", '\u{2009}'),
    ("thorn", '\u{00fe}'),
    ("tilde", '\u{02dc}'),
    ("times", '\u{00d7}'),
    ("trade", '\u{2122}'),
    ("uArr", '\u{21d1}'),
    ("uacute", '\u{00fa}'),
    ("uarr", '\u{2191}'),
    ("ucirc", '\u{00fb}'),
    ("ugrave", '\u{00f9}'),
    ("uml", '\u{00a8}'),
    ("upsih", '\u{03d2}'),
    ("upsilon", '\u{03c5}'),
    ("uuml", '\u{00fc}'),
    ("weierp", '\u{2118}'),
    ("xi", '\u{03be}'),
    ("yacute", '\u{00fd}'),
    ("yen", '\u{00a5}'),
    ("yuml", '\u{00ff}'),
    ("zeta", '\u{03b6}'),
    ("zwj", '\u{200d}'),
    ("zwnj", '\u{200c}'),
];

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
    HTML4_ENTITIES
        .binary_search_by_key(&entity, |&(name, _)| name)
        .ok()
        .map(|index| HTML4_ENTITIES[index].1)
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
        assert!(HTML4_ENTITIES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(
            decode_entities("&OElig;uvre &oelig; &Alpha;&Omega; &alpha;&omega;"),
            "Œuvre œ ΑΩ αω"
        );
        assert_eq!(
            decode_entities("&amp;&copy;&reg;&trade;&nbsp;&mdash;&ndash;&hellip;"),
            "&©®™\u{00a0}—–…"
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
