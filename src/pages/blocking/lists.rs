use std::collections::BTreeMap;

use adblock::{
    content_blocking::{CbRule, CbType},
    lists::{FilterSet, ParseOptions},
};
use anyhow::Result;

use crate::blocking::lists::validate_adblock_text;

pub(super) struct Converted {
    pub json: Vec<u8>,
    pub rules: usize,
}

pub(super) fn convert(body: Vec<u8>) -> Result<Converted> {
    let text = validate_adblock_text(body)?;
    // The crate turns an exception such as `gemini.yahoo.com#@#.ads` into "hide `.ads`
    // everywhere except there", even when the list never hides `.ads` everywhere. That hid
    // every Gmail message (`div.adn.ads`). Exceptions are kept out of its conversion and
    // only add their sites to a hide-everywhere rule for the same selector.
    let (exceptions, rest): (Vec<&str>, Vec<&str>) =
        text.lines().partition(|line| line.contains("#@#"));
    let mut rules = content_blocking(rest)?;
    let mut spared: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for rule in content_blocking(exceptions)? {
        if let (CbType::CssDisplayNone, Some(selector), None, Some(sites)) = (
            &rule.action.typ,
            rule.action.selector,
            &rule.trigger.if_domain,
            rule.trigger.unless_domain,
        ) {
            spared.entry(selector).or_default().extend(sites);
        }
    }
    for rule in &mut rules {
        let everywhere = rule.action.typ == CbType::CssDisplayNone
            && rule.trigger.if_domain.is_none()
            && rule.trigger.url_filter == ".*";
        let sites = rule.action.selector.as_ref().and_then(|s| spared.get(s));
        if let (true, Some(sites)) = (everywhere, sites) {
            let unless = rule.trigger.unless_domain.get_or_insert_with(Vec::new);
            unless.extend(sites.iter().cloned());
            unless.sort();
            unless.dedup();
        }
    }
    anyhow::ensure!(!rules.is_empty(), "The list has no usable rules.");
    Ok(Converted {
        json: serde_json::to_vec(&rules)?,
        rules: rules.len(),
    })
}

fn content_blocking(lines: Vec<&str>) -> Result<Vec<CbRule>> {
    let mut filters = FilterSet::new(true);
    filters.add_filter_list(lines.join("\n"), ParseOptions::default());
    let (rules, _) = filters
        .into_content_blocking()
        .map_err(|()| anyhow::anyhow!("Could not convert the list to WebKit rules."))?;
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    #[test]
    fn convert_makes_block_and_hide_rules() {
        let converted =
            convert(b"[Adblock Plus 2.0]\n/ads/probe.js$script\n##.adbox\n".to_vec()).unwrap();
        let rules: Value = serde_json::from_slice(&converted.json).unwrap();
        assert_eq!(converted.rules, rules.as_array().unwrap().len());
        assert!(rules.as_array().unwrap().iter().any(|rule| {
            rule["action"]["type"] == "block"
                && rule["trigger"]["url-filter"]
                    .as_str()
                    .unwrap()
                    .contains("probe")
        }));
        assert!(rules.as_array().unwrap().iter().any(|rule| {
            rule["action"]["type"] == "css-display-none" && rule["action"]["selector"] == ".adbox"
        }));
    }

    #[test]
    fn exceptions_only_spare_sites_from_hiding_everywhere() {
        let converted = convert(
            b"[Adblock Plus 2.0]\n##.adbox\nexample.org#@#.adbox\ngemini.yahoo.com#@#.ads\n"
                .to_vec(),
        )
        .unwrap();
        let rules: Value = serde_json::from_slice(&converted.json).unwrap();
        let hides: Vec<_> = rules
            .as_array()
            .unwrap()
            .iter()
            .filter(|rule| rule["action"]["type"] == "css-display-none")
            .collect();
        assert_eq!(hides.len(), 1, "{hides:?}");
        assert_eq!(hides[0]["action"]["selector"], ".adbox");
        assert_eq!(hides[0]["trigger"]["unless-domain"], json!(["example.org"]));
    }

    #[test]
    fn convert_refuses_pages_and_empty_lists() {
        for body in [
            b"<!doctype html><title>Page</title>".as_slice(),
            b"[Adblock Plus 2.0]\n! empty\n",
            b"\xff",
        ] {
            assert!(convert(body.to_vec()).is_err());
        }
    }
}
