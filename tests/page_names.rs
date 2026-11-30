#![cfg(feature = "desktop")]

use javascriptcore::{Context, ContextExt, ExceptionExt, ValueExt};
use serde_json::{json, Value};

fn names(short_name: &str, titles: &[&str]) -> Value {
    let context = Context::new();
    context.evaluate(include_str!("../src/chrome/assets/page-names.js"));
    let pages: Vec<_> = titles
        .iter()
        .map(|title| json!({ "title": title, "shortName": short_name }))
        .collect();
    let value = context.evaluate(&format!("pageNames({})", json!(pages)));
    if let Some(error) = context.exception() {
        panic!("{}", error.message().unwrap_or_default());
    }
    serde_json::from_str(&value.unwrap().to_json(0).unwrap()).unwrap()
}

#[test]
fn duplicate_names_begin_at_the_first_differing_word() {
    assert_eq!(
        names(
            "Reading notes",
            &[
                "Reading notes for winter break · Part 1",
                "Reading notes for winter break · Part 2",
                "Reading notes for winter break · Part 3",
            ],
        ),
        json!(["1", "2", "3"])
    );
}

#[test]
fn duplicate_names_omit_shared_words_after_the_difference() {
    assert_eq!(
        names(
            "Notes",
            &[
                "Draft notes · Étude · Archive",
                "Draft notes · Deltas · Archive"
            ]
        ),
        json!(["Étude", "Deltas"])
    );
}

#[test]
fn titles_that_differ_at_the_start_keep_their_first_words() {
    assert_eq!(
        names("Talk", &["Moss · Talk", "Soil · Talk"]),
        json!(["Moss", "Soil"])
    );
}

#[test]
fn an_unambiguous_short_name_stays_short() {
    assert_eq!(names("Notes", &["Reading notes · North"]), json!(["Notes"]));
}
