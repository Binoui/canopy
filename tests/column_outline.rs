#![cfg(feature = "desktop")]

use javascriptcore::{Context, ContextExt, ExceptionExt, ValueExt};
use serde_json::{json, Value};

fn outline(tree: &Value, budget: usize, opened: &[&str], earlier: bool) -> Value {
    let context = Context::new();
    context.evaluate(include_str!("../src/chrome/assets/column-outline.js"));
    let value = context.evaluate(&format!(
        "CanopyColumnOutline.outline({tree}, {budget}, {{ branches: new Set({}), earlier: {earlier}, away: new Set({}) }})",
        json!(opened), tree["openedAway"]
    ));
    if let Some(error) = context.exception() {
        panic!("{}", error.message().unwrap_or_default());
    }
    serde_json::from_str(&value.unwrap().to_json(0).unwrap()).unwrap()
}

fn page(id: &str, children: &[&str], shown: Option<u32>) -> Value {
    json!({
        "id": id, "children": children, "shownRank": shown,
        "face": { "state": "read", "playing": false }
    })
}

fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect()
}

#[test]
fn outline_keeps_creation_order_and_connects_flat_chains_and_forks() {
    let mut tree = json!({"tree":"root", "here":"c", "nodes":[
        page("root", &["a","d"], None),
        page("a", &["b","c"], None),
        page("b", &["flat"], None),
        page("flat", &[], None),
        page("c", &[], Some(0)),
        page("d", &["tail"], None),
        page("tail", &[], None),
    ]});
    let rows = outline(&tree, 20, &[], false);
    assert_eq!(ids(&rows), ["root", "a", "b", "flat", "c", "d", "tail"]);
    let fields = |key: &str| {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| r[key].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fields("depth"),
        json!([0, 1, 2, 2, 2, 1, 1]).as_array().unwrap().clone()
    );
    assert_eq!(
        fields("elbow"),
        json!([null, "mid", "mid", null, "last", "last", null])
            .as_array()
            .unwrap()
            .clone()
    );
    assert_eq!(rows[3]["through"], json!([1, 2]));
    assert_eq!(rows[3]["chain"], true);
    assert_eq!(rows[4]["through"], json!([1]));
    assert_eq!(rows[6]["through"], json!([]));
    assert_eq!(
        fields("onPath"),
        json!([true, true, false, false, true, false, false])
            .as_array()
            .unwrap()
            .clone()
    );
    tree["here"] = json!("tail");
    assert_eq!(ids(&outline(&tree, 20, &[], false)), ids(&rows));
}

fn branches() -> Value {
    let mut tree = json!({"tree":"root", "here":"here", "nodes":[
        page("root", &["old","seen","sound","recent","p"], Some(0)),
        page("old", &["dot"], None),
        page("dot", &["queued-child"], None),
        page("queued-child", &[], None),
        page("seen", &["last"], Some(1)),
        page("last", &[], Some(2)),
        page("sound", &["playing"], None),
        page("playing", &[], None),
        page("recent", &["read"], None),
        page("read", &[], Some(3)),
        page("p", &["q"], Some(4)),
        page("q", &["r"], Some(5)),
        page("r", &["here"], Some(6)),
        page("here", &[], Some(7)),
    ]});
    tree["nodes"][2]["face"]["state"] = json!("queued");
    tree["nodes"][7]["face"]["playing"] = json!(true);
    tree
}

#[test]
fn oldest_branches_fold_first_and_pick_the_last_shown_page() {
    let tree = branches();
    let rows = outline(&tree, 12, &[], false);
    assert_eq!(
        ids(&rows),
        [
            "root", "old", "seen", "last", "sound", "playing", "recent", "read", "p", "q", "r",
            "here"
        ]
    );
    assert_eq!(rows[1]["kind"], "branch");
    assert_eq!(rows[1]["page"], "old");
    assert_eq!(rows[1]["count"], 2);
    assert_eq!(rows[1]["dotted"], true);
    let rows = outline(&tree, 4, &[], false);
    assert_eq!(
        ids(&rows),
        ["root", "old", "seen", "sound", "playing", "recent", "read", "p", "q", "r", "here"]
    );
    assert_eq!(rows[2]["kind"], "branch");
    assert_eq!(rows[2]["page"], "last");
    assert_eq!(rows[2]["count"], 1);
    assert_eq!(rows[2]["dotted"], false);
    assert_eq!(rows[10]["current"], true);
}

#[test]
fn manual_open_protects_a_branch_and_its_ancestors_after_a_page_is_added() {
    let mut tree = branches();
    let rows = outline(&tree, 4, &["old"], false);
    assert_eq!(&ids(&rows)[..4], ["root", "old", "dot", "queued-child"]);
    tree["nodes"][2]["children"] = json!(["queued-child", "new"]);
    tree["nodes"]
        .as_array_mut()
        .unwrap()
        .insert(4, page("new", &[], None));
    let rows = outline(&tree, 4, &["dot"], false);
    assert_eq!(
        &ids(&rows)[..5],
        ["root", "old", "dot", "queued-child", "new"]
    );
    assert_eq!(rows[5]["kind"], "branch");
}

#[test]
fn earlier_fold_counts_its_branches_and_preserves_recent_path_pages() {
    let mut tree = json!({"tree":"root", "here":"here", "nodes":[
        page("root", &["a"], None),
        page("a", &["b","branch"], None),
        page("b", &["c"], Some(0)),
        page("c", &["d"], None),
        page("d", &["e"], None),
        page("e", &["tail1"], None),
        page("tail1", &["tail2"], Some(1)),
        page("tail2", &["tail3"], Some(2)),
        page("tail3", &["here"], Some(3)),
        page("here", &[], Some(4)),
        page("branch", &["twig"], None),
        page("twig", &[], None),
    ]});
    tree["nodes"][11]["face"]["state"] = json!("queued");
    let rows = outline(&tree, 11, &[], false);
    assert_eq!(rows[1]["kind"], "page", "branch folds before Earlier");
    assert_eq!(rows[10]["kind"], "branch");
    let rows = outline(&tree, 9, &[], false);
    assert_eq!(
        ids(&rows),
        ["root", "a", "b", "d", "e", "tail1", "tail2", "tail3", "here"]
    );
    assert_eq!(rows[1]["kind"], "earlier");
    assert_eq!(rows[1]["count"], 4);
    assert_eq!(rows[1]["dotted"], true);
    assert_eq!(rows[2]["kind"], "page");
    assert_eq!(rows[8]["current"], true);
    for protection in ["recent", "playing", "manual", "openedAway"] {
        let mut tree = tree.clone();
        let opened: &[&str] = if protection == "manual" {
            &["branch"]
        } else {
            &[]
        };
        if protection == "recent" {
            tree["nodes"][11]["shownRank"] = json!(5);
        } else if protection == "playing" {
            tree["nodes"][11]["face"]["playing"] = json!(true);
        } else if protection == "openedAway" {
            tree["nodes"][11]["putAway"] = json!([{"id": "closed", "descendants": 0}]);
            tree["openedAway"] = json!(["twig"]);
        }
        let rows = outline(&tree, 8, opened, false);
        assert_eq!(
            rows[1]["kind"], "page",
            "{protection} protects the path page"
        );
        assert!(
            ids(&rows).contains(&"twig"),
            "{protection} protects the branch"
        );
        if protection == "openedAway" {
            assert!(ids(&rows).contains(&"closed"));
        }
    }
    let rows = outline(&tree, 9, &[], true);
    assert_eq!(&ids(&rows)[..6], ["root", "a", "b", "c", "d", "e"]);
}

#[test]
fn put_away_groups_sit_beneath_their_parent_and_open_in_creation_order() {
    let mut tree = json!({"tree":"root", "here":"here", "nodes":[
        page("root", &["old","here"], None),
        page("old", &["leaf"], None),
        page("leaf", &[], None),
        page("here", &[], Some(0)),
    ]});
    tree["nodes"][1]["putAway"] = json!([
        {"id": "first", "descendants": 2}, {"id": "second", "descendants": 0}
    ]);
    tree["nodes"][0]["putAway"] = json!([{"id": "another", "descendants": 0}]);

    let rows = outline(&tree, 6, &[], false);
    assert_eq!(
        ids(&rows),
        ["root", "away:root", "old", "away:old", "leaf", "here"]
    );
    assert_eq!(rows[3]["count"], 4);
    assert_eq!(rows[1]["count"], 1);
    assert_eq!(rows[3]["depth"], 2);
    assert_eq!(rows[1]["depth"], 1);

    let folded = outline(&tree, 4, &[], false);
    assert_eq!(ids(&folded), ["root", "away:root", "old", "here"]);
    assert_eq!(folded[2]["count"], 1);

    tree["openedAway"] = json!(["old"]);
    let expanded = outline(&tree, 4, &[], false);
    assert_eq!(
        ids(&expanded),
        [
            "root",
            "away:root",
            "old",
            "first",
            "second",
            "leaf",
            "here"
        ]
    );
    assert_eq!(expanded[3]["kind"], "putAway");
    assert_eq!(expanded[3]["count"], 2);
    assert_eq!(expanded[4]["count"], 0);
}

#[test]
fn folded_branch_description_speaks_its_size_dot_and_own_depth() {
    let mut tree = branches();
    tree["nodes"][4]["depth"] = json!(1);
    tree["nodes"][5]["depth"] = json!(2);
    let rows = outline(&tree, 4, &[], false);
    assert_eq!(
        [&rows[1]["description"], &rows[2]["description"]],
        [
            &json!("folded branch, 3 pages, with a dot, depth 1"),
            &json!("folded branch, 2 pages, no dots, depth 1"),
        ]
    );
}

fn evaluate_assets(script: &str) -> Value {
    let context = Context::new();
    for source in [
        include_str!("../src/chrome/assets/page-names.js"),
        include_str!("../src/chrome/assets/column-outline.js"),
        include_str!("../src/chrome/assets/column-rows.js"),
        include_str!("../src/chrome/assets/tab-preview.js"),
    ] {
        context.evaluate(source);
    }
    let result = context.evaluate(script);
    if let Some(error) = context.exception() {
        panic!("{}", error.message().unwrap_or_default());
    }
    serde_json::from_str(&result.unwrap().to_json(0).unwrap()).unwrap()
}

#[test]
fn preview_cut_keeps_the_rest_and_counts_each_omission_within_the_budget() {
    let cases = [(10, 9), (10, 14), (7, 22), (3, 14), (10, 29)];
    let values = evaluate_assets(&format!(
        r#"{}.map(([budget, rest]) => {{
            const rows = Array.from({{length: 30}}, (_, i) => ({{i, current: i === rest, through: [i]}}));
            const {{above, shown, below}} = CanopyColumnOutline.windowAroundCurrent(rows, budget);
            return [above, shown[0].i, shown.at(-1).i, below,
                shown.includes(rows[rest]), shown.every(row => row === rows[row.through[0]]),
                shown.length + Number(above > 0) + Number(below > 0)];
        }})"#,
        json!(cases)
    ));
    assert_eq!(
        values,
        json!([
            [3, 3, 10, 19, true, true, 10],
            [8, 8, 15, 14, true, true, 10],
            [19, 19, 23, 6, true, true, 7],
            [14, 14, 14, 15, true, true, 3],
            [21, 21, 29, 0, true, true, 10]
        ])
    );
    assert_eq!(
        evaluate_assets("CanopyColumnOutline.windowAroundCurrent([{current:true}], 3)"),
        json!({"above":0, "shown":[{"current":true}], "below":0})
    );
}

#[test]
fn preview_and_column_rows_share_names_marks_guides_and_spoken_labels() {
    let pair = evaluate_assets(
        r#"(() => {
            const view = CanopyColumnRows.mount({
                esc: text => text.replace('&', '&amp;'),
                icon: type => type,
                pageIcon: (face, extra) => '<i>' + (face.playing ? 'playing ' : '')
                    + face.state + (face.live ? ' live' : '') + '</i>' + extra,
            });
            const face = (title, state, playing = false) => ({title, shortName: title, site: 'example.test', url: 'https://example.test', state, playing, live: playing});
            const root = {id:'a', depth:0, face:face('Start', 'read')};
            const branch = {id:'b', depth:1, face:face('A & B', 'queued', true)};
            const tree = view.forTree({tree:'a', nodes:[root, branch]});
            const row = {id:'b', page:'b', parent:'a', kind:'branch', through:[1], depth:2,
                onPath:true, elbow:'mid', dotted:true, count:4, description:'5 pages, waiting, depth 1'};
            const early = {id:'a', page:'a', kind:'earlier', depth:0, through:[], onPath:true, dotted:true, count:5};
            const names = tree.siblingNames([early, row]);
            return [row, early].map(item => [
                tree.renderColumn(item, names.get(item.id)), tree.renderPreview(item, names.get(item.id))]);
        })()"#,
    );
    let pairs = pair.as_array().unwrap();
    for row in pairs {
        let column = row[0].as_str().unwrap();
        let preview = row[1].as_str().unwrap();
        for part in ["data-path", "column-page", "column-name"] {
            assert!(column.contains(part) && preview.contains(part));
        }
        let label = |html: &str| {
            html.split("aria-label=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_owned()
        };
        assert_eq!(label(column), label(preview));
        for action in [
            "data-column-close",
            "data-column-fold",
            "data-column-earlier",
            "data-page-menu",
            "draggable",
        ] {
            assert!(!preview.contains(action));
        }
    }
    for part in [
        "column-guide mid",
        "playing queued live",
        "column-fold dotted",
        "A &amp; B",
    ] {
        assert!(pairs[0][0].as_str().unwrap().contains(part));
        assert!(pairs[0][1].as_str().unwrap().contains(part));
    }
    assert!(pairs[0][1]
        .as_str()
        .unwrap()
        .contains("data-preview-page=\"b\""));
    assert!(!pairs[1][1].as_str().unwrap().contains("data-preview-page"));
}

#[test]
fn preview_dwell_grace_and_stale_native_echo_use_a_fake_clock() {
    assert_eq!(
        evaluate_assets(include_str!("common/tab_preview_clock.js")),
        json!([
            "dwell",
            "confirmed",
            "retarget",
            "grace",
            "clear",
            "motion after drag",
            "list until decode",
            "stale revision",
            "failed decode",
            "decoded picture",
            "withdrawn picture",
            "short window",
            "picture opens tree"
        ])
    );
}
