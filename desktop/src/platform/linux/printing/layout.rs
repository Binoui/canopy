use super::portal::Properties;

#[derive(Debug, PartialEq, serde::Serialize)]
pub(super) struct Layout {
    dpi: i32,
    paper: [i32; 2],
    area: [i32; 4],
    landscape: bool,
    #[serde(skip_serializing)]
    pub(super) pages: Vec<[i32; 2]>,
    selection: bool,
}

fn text<'a>(fields: &'a Properties, name: &str) -> Option<Option<&'a str>> {
    fields
        .get(name)
        .map(|value| value.downcast_ref::<&str>())
        .transpose()
        .ok()
}

fn page_ranges(input: &str) -> Option<Vec<[i32; 2]>> {
    if input.len() > 16384 || input.split(',').count() > 1024 {
        return None;
    }
    let mut ranges = input
        .split(',')
        .map(|part| {
            let (from, to) = part.split_once('-').unwrap_or((part, part));
            let range = [from.trim().parse().ok()?, to.trim().parse().ok()?];
            (range[0] >= 0 && range[0] <= range[1] && range[1] < 100_000).then_some(range)
        })
        .collect::<Option<Vec<[i32; 2]>>>()?;
    ranges.sort_unstable();
    ranges.dedup_by(|next, last| {
        let joined = next[0] <= last[1].saturating_add(1);
        if joined {
            last[1] = last[1].max(next[1]);
        }
        joined
    });
    Some(ranges)
}

impl Layout {
    pub(super) fn new(
        settings: &Properties,
        page: &Properties,
        has_selection: bool,
    ) -> Option<Self> {
        let dpi = text(settings, "resolution")?
            .or(text(settings, "resolution-x")?)
            .unwrap_or("300")
            .parse::<i32>()
            .ok()?;
        if !(72..=9600).contains(&dpi) {
            return None;
        }
        let scale = text(settings, "scale")?.unwrap_or("100");
        if scale.parse::<f64>().ok()? != 100. {
            return None;
        }
        let length = |name: &str| {
            let mm = page.get(name)?.downcast_ref::<f64>().ok()?;
            (0. ..=5080.)
                .contains(&mm)
                .then(|| (mm / 25.4 * f64::from(dpi)).round() as i32)
        };
        let (width, height) = (length("Width")?, length("Height")?);
        let (left, top) = (length("MarginLeft")?, length("MarginTop")?);
        let (right, bottom) = (length("MarginRight")?, length("MarginBottom")?);
        let w = width - left - right;
        let h = height - top - bottom;
        if w <= 0 || h <= 0 {
            return None;
        }
        let orientation = text(page, "Orientation")?
            .or(text(settings, "orientation")?)
            .unwrap_or("portrait");
        let (paper, area, landscape) = match orientation {
            "portrait" => ([width, height], [left, top, w, h], false),
            "landscape" => ([height, width], [bottom, left, h, w], true),
            "reverse-portrait" | "reverse_portrait" => {
                ([width, height], [right, bottom, w, h], false)
            }
            "reverse-landscape" | "reverse_landscape" => {
                ([height, width], [top, right, h, w], true)
            }
            _ => return None,
        };
        let (pages, selection) = match text(settings, "print-pages")?.unwrap_or("all") {
            "all" => (Vec::new(), false),
            "selection" if has_selection => (Vec::new(), true),
            "ranges" => (page_ranges(text(settings, "page-ranges")??)?, false),
            _ => return None,
        };
        Some(Self {
            dpi,
            paper,
            area,
            landscape,
            pages,
            selection,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn properties<const N: usize>(fields: [(&str, Value<'_>); N]) -> Properties {
        fields
            .into_iter()
            .map(|(name, value)| (name.into(), value.try_into().unwrap()))
            .collect()
    }

    fn page(orientation: &str) -> Properties {
        properties([
            ("Width", 210f64.into()),
            ("Height", 297f64.into()),
            ("MarginLeft", 5f64.into()),
            ("MarginTop", 10f64.into()),
            ("MarginRight", 15f64.into()),
            ("MarginBottom", 20f64.into()),
            ("Orientation", orientation.to_owned().into()),
        ])
    }

    #[test]
    fn paper_turns_with_the_page_and_keeps_the_dialog_margins() {
        let settings = Properties::new();
        let portrait = Layout::new(&settings, &page("portrait"), true).unwrap();
        assert_eq!(portrait.paper, [2480, 3508]);
        assert_eq!(portrait.area, [59, 118, 2244, 3154]);
        assert!(!portrait.landscape);
        let reverse = Layout::new(&settings, &page("reverse_portrait"), false).unwrap();
        assert_eq!(reverse.area, [177, 236, 2244, 3154]);
        for (name, x, y) in [
            ("landscape", 236, 59),
            ("reverse_landscape", 118, 177),
            ("reverse-landscape", 118, 177),
        ] {
            let turned = Layout::new(&settings, &page(name), false).unwrap();
            assert_eq!(turned.paper, [3508, 2480]);
            assert_eq!(turned.area, [x, y, 3154, 2244]);
            assert!(turned.landscape);
        }
    }

    #[test]
    fn page_choice_follows_the_dialog_and_never_prints_unrequested_pages() {
        let choose = |pages: &str, ranges: &str| {
            let settings = properties([
                ("print-pages", pages.to_owned().into()),
                ("page-ranges", ranges.to_owned().into()),
            ]);
            Layout::new(&settings, &page("portrait"), true).map(|l| (l.pages, l.selection))
        };
        let ranges = properties([
            ("print-pages", "ranges".into()),
            ("page-ranges", "0,2".into()),
        ]);
        let approved = Layout::new(&ranges, &page("portrait"), false).unwrap();
        assert_eq!(approved.pages, [[0, 0], [2, 2]]);
        assert!(
            serde_json::to_value(approved)
                .unwrap()
                .get("pages")
                .is_none()
        );
        assert_eq!(choose("all", "0-1"), Some((vec![], false)));
        assert_eq!(choose("selection", "0-1"), Some((vec![], true)));
        assert_eq!(
            choose("ranges", "9-11,0-2,4,2-3"),
            Some((vec![[0, 4], [9, 11]], false))
        );
        for bad in ["", "3-1", "-1", "1-", "a", "0,,2", "99999999999"] {
            assert_eq!(choose("ranges", bad), None, "{bad}");
        }
        assert_eq!(choose("current", ""), None);
    }

    #[test]
    fn resolution_and_selection_must_be_supported() {
        let mut setup = page("portrait");
        let selection = properties([("print-pages", "selection".into())]);
        assert!(Layout::new(&selection, &setup, false).is_none());
        for dpi in ["0", "71", "unknown", "9601"] {
            let settings = properties([("resolution", dpi.into())]);
            assert!(Layout::new(&settings, &setup, false).is_none());
        }
        for scale in ["50", "unknown"] {
            let settings = properties([("scale", scale.into())]);
            assert!(Layout::new(&settings, &setup, false).is_none());
        }
        let settings = properties([
            ("scale", "100".into()),
            ("resolution-x", "600".into()),
            ("orientation", "landscape".into()),
        ]);
        setup.remove("Orientation");
        let value = Layout::new(&settings, &setup, false).unwrap();
        assert_eq!(value.paper, [7016, 4961]);
        assert_eq!(value.dpi, 600);
        assert!(Layout::new(&settings, &page("bad-landscape"), false).is_none());
        let invalid = properties([("print-pages", 1u32.into())]);
        assert!(Layout::new(&invalid, &setup, false).is_none());
    }

    #[test]
    fn unusable_paper_is_refused() {
        for (name, value) in [
            ("Width", f64::NAN),
            ("Width", 0.),
            ("Height", -1.),
            ("Height", 1e9),
            ("MarginLeft", 200.),
        ] {
            let mut page = page("portrait");
            page.insert(name.into(), value.into());
            assert_eq!(
                Layout::new(&Properties::new(), &page, false),
                None,
                "{name}"
            );
        }
        let mut incomplete = page("portrait");
        incomplete.remove("MarginTop");
        assert_eq!(Layout::new(&Properties::new(), &incomplete, false), None);
    }
}
