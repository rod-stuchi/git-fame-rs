//! Golden tests: reports must be byte-identical to Python git-fame's `tabulate()`.
//! Regenerate the expectations with `just golden`.

use git_fame::num::Num;
use git_fame::output::{self, Cost, Options};
use git_fame::stats::{AuthStats, AuthorStats, Cell, Totals};
use serde_json::Value;

fn num(v: &Value) -> Num {
    match v.as_i64() {
        Some(i) => Num::Int(i),
        None => Num::Float(v.as_f64().expect("number")),
    }
}

fn auth_stats(v: &Value) -> AuthStats {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(auth, s)| {
            let mut stats = AuthorStats {
                files: s["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_owned()).collect(),
                atimes: s["atimes"].as_array().unwrap().iter().map(|t| t.as_i64().unwrap()).collect(),
                ..AuthorStats::default()
            };
            stats.add("loc", num(&s["loc"]));
            stats.add("commits", num(&s["commits"]));
            (auth.clone(), stats)
        })
        .collect()
}

fn totals(v: &Value) -> Totals {
    v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), Cell::Num(num(v)))).collect()
}

fn options(v: &Value) -> Options {
    let mut opts = Options::default();
    if let Some(b) = v["backend"].as_str() {
        opts.backend = b.into();
    }
    if let Some(s) = v["sort"].as_str() {
        opts.sort = s.into();
    }
    if let Some(cost) = v["cost"].as_array() {
        let has = |c: &str| cost.iter().any(|x| x == c);
        opts.cost = Cost { hours: has("hours"), months: has("months") };
    }
    opts.row_nums = v["row_nums"].as_bool().unwrap_or(false);
    opts.min_sort_val = v["min_sort_val"].as_f64().unwrap_or(0.0);
    if let Some(w) = v["width"].as_u64() {
        opts.width = w as usize;
    }
    opts
}

#[test]
fn matches_python_tabulate() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("golden/tabulate.json")).unwrap();
    let mut failures = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let got = output::tabulate(&auth_stats(&case["stats"]), &totals(&case["tot"]), &options(&case["opts"]));
        match (&case["expected"], got) {
            (Value::String(want), Ok(got)) if *want == got => {}
            (Value::Object(err), Err(_)) if err.contains_key("error") => {}
            (want, got) => {
                failures.push(format!("--- {name}\nwant:\n{}\ngot:\n{got:?}\n", want.as_str().unwrap_or("<error>")))
            }
        }
    }
    assert!(failures.is_empty(), "{}/{} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}

#[test]
fn every_format_is_covered() {
    let cases = include_str!("golden/tabulate.json");
    for fmt in output::formats() {
        assert!(cases.contains(&format!("\"format:{fmt}\"")), "no golden case for {fmt} (run `just golden`)");
    }
}
