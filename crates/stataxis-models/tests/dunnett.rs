//! Dunnett in the multifactor ANOVA against R `multcomp`, with an unbalanced
//! synthetic design of two factors.

use serde_json::{json, Value};
use stataxis_core::{Column, RunContext, Table};
use stataxis_models::anova::anova;

const DATA: &str = "a1,b1,12.26 a1,b1,11.35 a1,b1,13.07 a2,b1,14.02 a2,b1,15.26 a3,b1,15.43 a4,b1,14.36 a4,b1,15.64 a4,b1,18.18 a4,b1,18.03 a1,b2,13.38 a1,b2,12.72 a2,b2,14.46 a2,b2,13.95 a2,b2,14.04 a3,b2,15.5 a3,b2,16.7 a3,b2,15.25 a4,b2,16.48 a1,b3,13.06 a1,b3,15.25 a2,b3,14.9 a2,b3,16.27 a3,b3,17.55 a3,b3,16.71 a3,b3,15.66 a3,b3,17.51 a4,b3,18.39 a4,b3,16.19 a4,b3,18.79";

fn table() -> Table {
    let rows: Vec<Vec<&str>> = DATA.split(' ').map(|r| r.split(',').collect()).collect();
    let text = |k: usize| rows.iter().map(|r| Some(r[k])).collect::<Vec<_>>();
    Table::new(vec![Column::text("a", &text(0)), Column::text("b", &text(1)), Column::numeric("y", rows.iter().map(|r| r[2].parse().unwrap()).collect())])
}
fn run(p: Value) -> stataxis_core::Result<Vec<Vec<Value>>> {
    let r = anova(&table(), &serde_json::from_value(p).unwrap(), &RunContext::default())?;
    let t = r.tables.iter().find(|t| t.id == "comparisons").unwrap();
    Ok(t.rows.iter().map(|r| r.iter().map(|c| serde_json::to_value(c).unwrap()).collect()).collect())
}

#[test]
fn each_level_against_the_control() {
    // glht(lm(y ~ a + b), mcp(a = "Dunnett")): estimates, adjusted p-values and the
    // critical point 2.5051 times the standard error.
    let rows = run(json!({ "response": "y", "factors": ["a", "b"], "order": 1, "comparison": "dunnett", "controls": { "a": "a1", "b": "b2" } })).unwrap();
    let a: Vec<&Vec<Value>> = rows.iter().filter(|r| r[0] == "a").collect();
    let expected = [("a2 - a1", 1.6624498531, 1.38313984546, 1.6197698516e-02), ("a3 - a1", 2.9660996840, 1.36646146155, 2.9099335453e-05), ("a4 - a1", 3.8997724677, 1.33898422800, 2.9693113079e-07)];
    assert_eq!(a.len(), 3);
    for (r, (name, difference, margin, p)) in a.iter().zip(expected) {
        assert_eq!(r[1], name);
        assert!((r[2].as_f64().unwrap() - difference).abs() < 1e-8, "{r:?}");
        assert!((r[3].as_f64().unwrap() - margin).abs() < 2e-4, "{r:?}");
        assert!((r[4].as_f64().unwrap() - p).abs() < 2e-5, "{r:?}");
        assert_eq!(r[5], true);
    }
    // The other factor is compared with the level asked for.
    let b: Vec<&Value> = rows.iter().filter(|r| r[0] == "b").map(|r| &r[1]).collect();
    assert_eq!(b, ["b1 - b2", "b3 - b2"]);
}

#[test]
fn interactions_and_unknown_controls() {
    let rows = run(json!({ "response": "y", "factors": ["a", "b"], "order": 2, "comparison": "dunnett" })).unwrap();
    // Eleven cells against that of both controls.
    assert_eq!(rows.iter().filter(|r| r[0] == "a:b").count(), 11);
    assert!(run(json!({ "response": "y", "factors": ["a", "b"], "comparison": "dunnett", "controls": { "a": "z" } })).is_err());
}
