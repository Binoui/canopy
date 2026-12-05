#![cfg(feature = "desktop")]

use javascriptcore::{Context, ContextExt, ExceptionExt, ValueExt};
use serde_json::{json, Value};

fn plan(script: &str) -> Value {
    let context = Context::new();
    context.evaluate(include_str!("../src/chrome/assets/motion-plan.js"));
    context.evaluate(
        r#"
        const { policy, planList, treeChange, tabGeometryChanged, hostRules } = CanopyMotionPlan;
        const item = (key, role, extra) => ({ key, role, page: key, signature: '', ...extra });
        const lane = (items = [], extra) => ({visible: true, box: {w: 100, h: 40},
          items: items.map(value => Array.isArray(value) ? item(...value) : item(value)),
          dots: new Set(), leavers: new Set(), ...extra});
        const strip = {swap: 'slide', reorder: 'reappear'};
        const rows = {swap: 'rise', travel: 'highlight'};
        const tabs = {reorder: 'slide', travel: 'mark'};
        const cause = {tree: {direction: 1}};
        const list = (spec, before, after) => {
          const plan = planList(spec, lane(before), lane(after), 'move');
          return [Object.fromEntries([...plan.items].map(([key, {kind, from}]) => [key, from ? [kind, from] : kind])), [...plan.movers]];
        };
        "#,
    );
    let result = context.evaluate(script);
    if let Some(error) = context.exception() {
        panic!("{}", error.message().unwrap_or_default());
    }
    serde_json::from_str(&result.unwrap().to_json(0).unwrap()).unwrap()
}

#[test]
fn policy_orders_preference_drag_first_refit_swap_and_visibility() {
    assert_eq!(
        plan(
            r#"(() => {
              const facts = {before: lane(), after: lane(), spec: strip, cause};
              const hidden = lane([], {visible: false, box: {w: 0, h: 0}});
              return [
                {reduced: true}, {dragging: true}, {first: true}, {box: {w: 99, h: 40}},
                {after: lane([], {box: {w: 100, h: 41}})}, {}, {before: hidden}, {after: hidden},
                {cause: {tree: null}, before: hidden}, {spec: tabs, after: lane([['a', null, { selected: true }]])},
                {cause: {tree: null}},
              ].map(extra => policy({...facts, ...extra}));
            })()"#,
        ),
        json!([
            "still", "still", "still", "still", "still", "swap", "swap", "still", "still", "move",
            "move"
        ])
    );
}

#[test]
fn unchanged_tabs_refit_at_once_on_the_start_surface() {
    assert_eq!(
        plan(
            r#"(() => {
              const a = ['a', null, {width: '200px', selected: true}];
              const start = ['a', null, {width: '140px'}];
              const hidden = ['a', null, {width: '140px', hidden: true}];
              const before = lane([a]);
              const opts = {spec: tabs, cause: {tree: null}, before};
              return [
                policy({...opts, after: lane([start])}),
                policy({...opts, after: lane([])}),
                policy({...opts, before: lane([start]), after: before}),
                tabGeometryChanged(before, lane([['a', null, {width: '200px'}]])),
                tabGeometryChanged(before, lane([start])),
                tabGeometryChanged(before, lane([hidden])),
              ];
            })()"#,
        ),
        json!(["still", "move", "move", false, true, true])
    );
}

#[test]
fn strip_steps_and_adjacent_later_tabs_keep_their_order() {
    assert_eq!(
        plan(
            r#"(() => {
              const before = [['p', 'previous'], ['a', 'current'], ['b', 'later'], ['c', 'later']];
              const followed = [['a', 'previous'], ['n', 'current'], ['b', 'later'], ['c', 'later']];
              const back = [['p', 'previous'], ['a', 'current'], ['n', 'next'], ['b', 'later'], ['c', 'later']];
              return [list(strip, before, followed), list(strip, followed, back),
                list(strip, before, [['a', 'previous'], ['b', 'current'], ['c', 'later']]),
                list(strip, before, [['parent', 'previous'], ['b', 'current'], ['c', 'later']])];
            })()"#,
        ),
        json!([
            [{"a":"stay","n":"enter","b":"stay","c":"stay","p":"leave"}, []],
            [{"p":"enter","a":"stay","n":"stay","b":"stay","c":"stay"}, []],
            [{"a":"stay","b":"stay","c":"stay","p":"leave"}, []],
            [{"parent":"enter","b":"stay","c":"stay","a":"leave","p":"leave"}, []]
        ])
    );
}

#[test]
fn a_crossing_strip_tab_reappears_but_a_reordered_tree_tab_stays() {
    assert_eq!(
        plan(
            r#"(() => {
              const before = [['a','current'], ['b','later'], ['c','later']];
              const after = [['c','current'], ['b','later']];
              return [list(strip, before, after), list(tabs, before, after)];
            })()"#,
        ),
        json!([
            [{"c":"enter","b":"stay","a":"leave"}, ["c"]],
            [{"c":"stay","b":"stay","a":"leave"}, []]
        ])
    );
}

#[test]
fn only_the_history_back_replacement_morphs_in_the_same_gap() {
    assert_eq!(
        plan(
            r#"[
              list(strip, ['column', ['history-back','previous'], ['a','current']], ['column', ['p','previous'], ['a','current']]),
              list(strip, ['column', ['p','previous'], ['a','current']], [['history-back','previous'], 'column', ['a','current']]),
            ]"#,
        ),
        json!([
            [{"column":"stay","p":["morph","history-back"],"a":"stay"}, []],
            [{"column":"stay","history-back":"enter","p":"leave","a":"stay"}, []]
        ])
    );
}

#[test]
fn dividers_counts_tabs_and_rows_enter_and_leave_and_hidden_tabs_switch_at_once() {
    assert_eq!(
        plan(
            r#"[
              list(strip, ['a', 'b', 'divider', 'more-later'], ['column', 'a', 'c', 'other-read']),
              list(rows, ['a','b','c'], ['a','folder','c']),
              list(tabs, ['a', 'b', ['c', null, {hidden: true}], 'd'], ['a', ['b', null, {hidden: true}], 'c', 'e']),
            ]"#,
        ),
        json!([
            [{"column":"enter","a":"stay","c":"enter","other-read":"enter","b":"leave","divider":"leave","more-later":"leave"}, []],
            [{"a":"stay","folder":"enter","c":"stay","b":"leave"}, []],
            [{"a":"stay","b":"instant","c":"instant","e":"enter","d":"leave"}, []]
        ])
    );
}

#[test]
fn an_unfitted_tab_and_the_new_tree_placeholder_replacement_appear_at_once() {
    assert_eq!(
        plan(
            r#"(() => {
              const placeholder = lane(['a'], {placeholder: true});
              const real = lane(['a', ['b', null, {selected: true, width: '200px'}]]);
              const unfitted = lane(['a', ['b', null, {selected: true, width: '', unfitted: true}]]);
              return [
                planList(tabs, placeholder, real, 'move').items.get('b').kind,
                planList(tabs, lane(['a']), unfitted, 'move').items.get('b').kind,
                planList(tabs, unfitted, real, 'move').items.get('b').kind,
                planList(tabs, lane(['a']), real, 'move').items.get('b').kind,
              ];
            })()"#,
        ),
        json!(["instant", "instant", "instant", "enter"])
    );
}

#[test]
fn the_live_tab_row_paints_until_the_placeholder_replacement_is_fitted() {
    assert_eq!(
        plan(
            r#"(() => {
              const start = lane(['a'], {placeholder: true});
              const unfitted = lane(['a', ['b', null, {selected: true, unfitted: true}]]);
              const fitted = lane(['a', ['b', null, {selected: true, width: '200px'}]]);
              return [[start, unfitted], [unfitted, fitted], [start, fitted], [lane(['a']), fitted]]
                .map(([before, after]) => policy({before, after, spec: tabs, cause}));
            })()"#,
        ),
        json!(["still", "still", "still", "move"])
    );
}

#[test]
fn an_interrupted_exit_returns_and_dots_pop_only_on_gain() {
    assert_eq!(
        plan(
            r#"(() => {
              const before = lane(['a', 'c'], {leavers: new Set(['b']), dots: new Set(['a', 'hidden'])});
              const after = lane(['a', 'b', 'c', 'new', 'hidden'], {dots: new Set(['a', 'hidden', 'c', 'new'])});
              const plan = planList(strip, before, after, 'move');
              return [plan.items.get('b').kind, plan.pops, planList(strip, before, after, 'still').pops,
                planList(strip, before, after, 'swap', cause).direction, planList(tabs, before, after, 'move', cause).pops];
            })()"#,
        ),
        json!(["return", ["c", "new"], [], 1, []])
    );
}

#[test]
fn marks_travel_between_shown_items() {
    assert_eq!(
        plan(
            r#"[true,false].flatMap(shown => [[tabs, 'selected'], [rows, 'current']].map(([spec, flag]) => {
              const before = lane([['a', null, {[flag]: true}], 'b']);
              const after = lane(['a', ['b', null, {[flag]: true, shown}]]);
              return planList(spec, before, after, 'move').travel;
            }))"#,
        ),
        json!([{"from":"a","to":"b"}, {"from":"a","to":"b"}, null, null])
    );
}

#[test]
fn tree_change_uses_new_order_and_fades_without_an_origin() {
    assert_eq!(
        plan(
            r#"(() => {
              const frame = (ids, active) => ({tabs: ids.map(id => ({id, active: id === active}))});
              const before = frame(['a','b','c'], 'b');
              return ['a','b','c'].map(id => treeChange(before, frame(['a','b','c'], id), 'reading'))
                .concat([treeChange(before, frame(['c','a'], 'c'), 'reading'), treeChange(before, frame(['b','a'], 'a'), 'start'),
                  treeChange(null, frame(['a'], 'a'), 'reading'), treeChange(before, frame([], null), 'reading')]);
            })()"#,
        ),
        json!([{"direction":-1}, null, {"direction":1}, {"direction":0}, {"direction":0}, {"direction":0}, null])
    );
}

#[test]
fn shadow_style_rewriting_preserves_literals_and_reaches_nested_rules() {
    assert_eq!(
        plan(
            r#"hostRules(`:root{--bg:#fff}:root.dark x,:root:not(.dark) y{content:":root:hover";background:url("x:hover")}
    @media (width > 0px) {:root.dark:not(:is(.a, .b)) [title=":hover"]:hover:focus-visible:focus-within:focus {color:green}}`)"#,
        ),
        json!(":host{--bg:#fff}:host(.dark) x,:host(:not(.dark)) y{content:\":root:hover\";background:url(\"x:hover\")}\n    @media (width > 0px) {:host(.dark:not(:is(.a, .b))) [title=\":hover\"]:is(:hover, [data-m-hover]):is(:focus-visible, [data-m-focus-visible]):is(:focus-within, [data-m-focus-within]):is(:focus, [data-m-focus]) {color:green}}")
    );
}
