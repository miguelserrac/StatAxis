//! Repeated measures, agreement, reliability, outliers and comparisons with a
//! control against other programs. The samples are synthetic unless a source is named.

use serde_json::{json, Value};
use stataxis_core::i18n::{render, Lang};
use stataxis_core::{AnalysisResult, Cell, Column, ResultTable, Status, Table};
use stataxis_stats::agreement::{alpha_limits, cohen, fleiss, kappa, reliability, scores, Weights};
use stataxis_stats::analysis::hypothesis_test;
use stataxis_stats::dunnett::Dunnett;
use stataxis_stats::outliers::{esd, grubbs, outliers, Side};
use stataxis_stats::repeated::{friedman, mcnemar, repeated};

/// Columns `c1`, `c2`… of one digit for each case.
fn digits(text: &str) -> Table {
    let rows: Vec<Vec<f64>> = text.split_whitespace().map(|r| r.bytes().map(|b| f64::from(b - b'0')).collect()).collect();
    Table::new((0..rows[0].len()).map(|j| Column::numeric(format!("c{}", j + 1), rows.iter().map(|r| r[j]).collect())).collect())
}
fn names(k: usize) -> Vec<String> {
    (1..=k).map(|j| format!("c{j}")).collect()
}
fn table<'a>(r: &'a AnalysisResult, id: &str) -> &'a ResultTable {
    r.tables.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("{id}"))
}
fn number(c: &Cell) -> f64 {
    serde_json::to_value(c).unwrap().as_f64().unwrap_or(f64::NAN)
}
fn column(t: &ResultTable, k: usize) -> Vec<f64> {
    t.rows.iter().map(|r| number(&r[k])).collect()
}
fn text(r: &AnalysisResult) -> String {
    let all: Vec<String> = r.interpretation.iter().map(|i| render(i, Lang::Es).into_owned()).collect();
    all.join("\n")
}
fn metric(r: &AnalysisResult, key: &str) -> f64 {
    r.metrics.iter().find(|m| m.key == key).map(|m| number(&m.value)).unwrap_or_else(|| panic!("{key}"))
}
fn close(a: &[f64], b: &[f64], tol: f64) {
    assert_eq!(a.len(), b.len(), "{a:?} {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() <= tol * y.abs().max(1e-3), "{a:?} {b:?}");
    }
}
macro_rules! run {
    ($f:expr, $t:expr, $p:expr) => {
        $f($t, &serde_json::from_value::<_>($p).unwrap())
    };
}

const BLOCKS: [[f64; 4]; 12] = [[14.0, 6.0, 12.0, 12.0], [11.0, 13.0, 9.0, 14.0], [8.0, 17.0, 11.0, 11.0], [8.0, 8.0, 7.0, 10.0], [12.0, 12.0, 14.0, 13.0], [11.0, 15.0, 13.0, 13.0], [9.0, 12.0, 14.0, 12.0], [8.0, 11.0, 7.0, 10.0], [12.0, 13.0, 11.0, 14.0], [-1.0, 8.0, 4.0, 4.0], [12.0, 14.0, 11.0, 12.0], [11.0, 12.0, 14.0, 15.0]];

fn blocks() -> Table {
    Table::new((0..4).map(|j| Column::numeric(format!("c{}", j + 1), BLOCKS.iter().map(|r| r[j]).collect())).collect())
}

#[test]
fn friedman_and_its_pairs() {
    // scipy.stats.friedmanchisquare; F of Iman and Davenport with scipy.stats.f.
    let f = friedman(&BLOCKS.iter().map(|r| r.to_vec()).collect::<Vec<_>>()).unwrap();
    close(&[f.statistic, f.p_value, f.w, f.f, f.f_p], &[8.973214285714285, 0.02964914520777198, 0.24925595238095236, 3.6521308225966296, 0.02230187047434856], 1e-9);
    // scikit-posthocs: posthoc_siegel_friedman without and with Holm, posthoc_nemenyi_friedman.
    let holm = [0.134283477537622, 0.9535334479971604, 0.08553174813420039, 0.3992278850648948, 0.9535334479971604, 0.32796128400153157];
    let r = run!(repeated, &blocks(), json!({ "test": "friedman", "columns": names(4) })).unwrap();
    let post = table(&r, "post_hoc");
    close(&column(post, 4), &[0.026856695507524397, 0.4767667239985802, 0.014255291355700065, 0.13307596168829827, 0.8125242693153686, 0.08199032100038289], 1e-9);
    close(&column(post, 5), &holm, 1e-9);
    let r = run!(repeated, &blocks(), json!({ "test": "friedman", "columns": names(4), "correction": "nemenyi" })).unwrap();
    close(&column(table(&r, "post_hoc"), 5), &[0.11949503728587241, 0.8925797701103613, 0.06790001483441654, 0.4361919934943108, 0.9953080990641103, 0.30327279497091786], 2e-5);
}

#[test]
fn one_row_for_each_measure_gives_the_same() {
    let (mut who, mut what, mut value) = (vec![], vec![], vec![]);
    for (i, r) in BLOCKS.iter().enumerate() {
        for (j, v) in r.iter().enumerate() {
            who.push(i as f64);
            what.push(Some(["a", "b", "c", "d"][j]));
            value.push(*v);
        }
    }
    let make = |value: Vec<f64>| Table::new(vec![Column::numeric("quien", who.clone()), Column::text("dieta", &what), Column::numeric("valor", value)]);
    let p = json!({ "test": "friedman", "long": true, "value": "valor", "condition": "dieta", "subject": "quien" });
    let r = run!(repeated, &make(value.clone()), p.clone()).unwrap();
    close(&[metric(&r, "chi2")], &[8.973214285714285], 1e-9);
    // Without one of its values the whole subject is left out, and it says so.
    value[5] = f64::NAN;
    let r = run!(repeated, &make(value.clone()), p.clone()).unwrap();
    assert_eq!(metric(&r, "n"), 11.0);
    assert!(text(&r).ends_with(": 1."));
    // The three columns must be different.
    assert!(run!(repeated, &make(value.clone()), json!({ "test": "friedman", "long": true, "value": "valor", "condition": "quien", "subject": "quien" })).is_err());
    // Two values of a subject in the same condition are an error.
    who[1] = 0.0;
    let mut again = what.clone();
    again[1] = Some("a");
    let t = Table::new(vec![Column::numeric("quien", who), Column::text("dieta", &again), Column::numeric("valor", value)]);
    assert!(run!(repeated, &t, p).is_err());
}

/// Table with so many cases of each combination of two answers.
fn answers(c: [[usize; 2]; 2]) -> Table {
    let (mut a, mut b) = (vec![], vec![]);
    for (i, x) in ["si", "no"].iter().enumerate() {
        for (j, y) in ["si", "no"].iter().enumerate() {
            for _ in 0..c[i][j] {
                a.push(Some(*x));
                b.push(Some(*y));
            }
        }
    }
    Table::new(vec![Column::text("antes", &a), Column::text("despues", &b)])
}

#[test]
fn mcnemar_exact_and_asymptotic() {
    // statsmodels.stats.contingency_tables.mcnemar: exact, corrected and plain.
    let m = mcnemar(6, 16);
    close(&[m.exact, m.corrected.0, m.corrected.1, m.plain.0, m.plain.1], &[0.052478790283203125, 3.6818181818181817, 0.055008833629265896, 4.545454545454546, 0.0330062576612325], 1e-9);
    let m = mcnemar(30, 12);
    close(&[m.exact, m.corrected.0, m.corrected.1, m.plain.0, m.plain.1], &[0.007915897334896727, 6.880952380952381, 0.008711912962379598, 7.714285714285714, 0.00547855324254737], 1e-9);

    let p = |method: &str| json!({ "test": "mcnemar", "columns": ["antes", "despues"], "positive": "si", "method": method });
    let t = answers([[20, 30], [12, 38]]);
    let r = run!(repeated, &t, p("auto")).unwrap();
    // 42 changes: asymptotic. Limits of Bonett and Price (2012) worked out in Python,
    // and the ratio with scipy.stats.binomtest(12, 42).proportion_ci.
    close(&[metric(&r, "p_value"), metric(&r, "difference"), metric(&r, "ci_low"), metric(&r, "ci_high"), metric(&r, "odds_ratio")], &[0.008711912962379598, -0.18, -0.2992436803065801, -0.05369749616400807, 0.4], 1e-9);
    assert!(text(&r).contains("0,19 a 0,80"), "{}", text(&r));
    // With 22 changes, exact on its own; asking for the other one warns and offers the exact one.
    let t = answers([[59, 6], [16, 80]]);
    close(&[metric(&run!(repeated, &t, p("auto")).unwrap(), "p_value")], &[0.052478790283203125], 1e-9);
    let r = run!(repeated, &t, p("asymptotic")).unwrap();
    let c = r.assumptions.iter().find(|a| a.key == "discordant").unwrap();
    assert_eq!((c.status, &c.action.as_ref().unwrap().params), (Status::Violated, &json!({ "method": "exact" })));
}

#[test]
fn cochran_and_its_pairs() {
    // statsmodels: cochrans_q and mcnemar(exact=True) of each pair.
    let t = digits("000 010 101 000 011 111 011 000 111 011 111 011 001 111 111 001 001 000 111 000 011 011 010 000 001 011 000 110 111 010");
    let r = run!(repeated, &t, json!({ "test": "cochran", "columns": names(3), "positive": "1" })).unwrap();
    close(&[metric(&r, "q"), metric(&r, "p_value")], &[11.375, 0.003388052521834713], 1e-9);
    let post = table(&r, "post_hoc");
    close(&column(post, 5), &[0.01171875, 0.00634765625, 1.0], 1e-9);
    close(&column(post, 6), &[0.0234375, 0.01904296875, 1.0], 1e-9);
    // Two measures go to McNemar and three do not fit in it.
    assert!(run!(repeated, &t, json!({ "test": "cochran", "columns": names(2) })).is_err());
    assert!(run!(repeated, &t, json!({ "test": "mcnemar", "columns": names(3) })).is_err());
}

const RATINGS: &str = "111 122 111 444 212 433 111 434 221 121 122 222 112 444 344 333 111 233 212 443 444 444 344 433 222 223 111 234 234 442 132 231 422 322 111 334 222 444 344 122";

#[test]
fn kappa_of_two_raters() {
    let t = digits(RATINGS);
    // statsmodels.stats.inter_rater.cohens_kappa: kappa, its error and that under chance.
    let r = run!(kappa, &t, json!({ "columns": names(2) })).unwrap();
    let k = table(&r, "kappa");
    close(&column(k, 1), &[0.3671940049958368, 0.589041095890411, 0.7600767754318618], 1e-9);
    close(&column(k, 2), &[0.10257395183961455, 0.08068645301708814, 0.06451421777482945], 1e-9);
    close(&column(k, 3), &[0.16615275363824622, 0.430898553936635, 0.6336312321024222], 1e-9);
    // R irr::kappa2, z of the three.
    close(&column(k, 7), &[4.0700906178, 5.1609501236, 4.8493138647], 1e-9);
    let r = run!(kappa, &t, json!({ "columns": names(2), "weights": "quadratic" })).unwrap();
    close(&[metric(&r, "kappa")], &[0.7600767754318618], 1e-9);
    // Everything in one category leaves nothing to compare.
    assert!(cohen(&[vec![9.0, 0.0], vec![0.0, 0.0]], Weights::None).is_err());
}

#[test]
fn the_order_of_the_categories_changes_the_weights() {
    let (a, b) = (["bajo", "medio", "alto", "alto", "bajo", "medio"], ["medio", "medio", "alto", "medio", "bajo", "bajo"]);
    let t = Table::new(vec![Column::text("a", &a.map(Some)), Column::text("b", &b.map(Some))]);
    let run = |order: Value| run!(kappa, &t, json!({ "columns": ["a", "b"], "weights": "linear", "order": order })).unwrap();
    // R irr::kappa2(…, "equal") with the categories coded 1 to 3, and in alphabetical order.
    assert!((metric(&run(json!(["bajo", "medio", "alto"])), "kappa") - 0.4).abs() < 1e-9);
    let r = run(json!([]));
    assert!((metric(&r, "kappa") - 0.25).abs() < 1e-9);
    assert!(r.assumptions.iter().any(|c| c.key == "order" && c.status == Status::Warn));
}

#[test]
fn kappa_of_several_raters() {
    // R irr::kappam.fleiss(detail = TRUE); error of kappa from a numerical delta method in Python.
    let r = run!(kappa, &digits(RATINGS), json!({ "columns": names(3) })).unwrap();
    let k = table(&r, "kappa");
    close(&[number(&k.rows[0][1]), number(&k.rows[0][2]), number(&k.rows[0][7])], &[0.39450569987, 0.07694186416, 7.4081573188], 1e-7);
    let c = table(&r, "categories");
    close(&column(c, 2), &[0.556, 0.314, 0.165, 0.498], 2e-3);
    close(&column(c, 3), &[6.086, 3.443, 1.809, 5.460], 2e-4);
    // Fleiss (1971), diagnoses of 30 patients by 6 psychiatrists: κ = 0.430, z = 17.65.
    let votes: Vec<Vec<f64>> = "444444 222555 233335 555555 222444 113333 333355 113334 114444 555555 144444 124444 222333 144444 224445 333335 111455 111112 224444 133555 555555 244444 224555 114444 144445 222224 111155 224444 133333 555555".split_whitespace().map(|r| (1..=5u8).map(|j| r.bytes().filter(|b| b - b'0' == j).count() as f64).collect()).collect();
    let (k, ..) = fleiss(&votes).unwrap();
    close(&[k.value, k.value / k.se_null], &[0.43024452006, 17.65183058299], 1e-9);
}

#[test]
fn cronbach_and_its_items() {
    // R psych::alpha: raw and standardised alpha, r.drop and alpha.drop; interval of pingouin.cronbach_alpha.
    let t = digits("45246 46546 12525 67645 43246 23545 43225 43433 44336 44654 64657 75261 64365 45445 64653 44645 45345 46445 66463 54654 33536 56656 77674 33544 34644");
    let r = run!(reliability, &t, json!({ "columns": names(5) })).unwrap();
    close(&[metric(&r, "alpha"), metric(&r, "standardized"), metric(&r, "average_r")], &[0.483416431823, 0.487332373218, 0.159745987671], 1e-9);
    close(&[metric(&r, "ci_low"), metric(&r, "ci_high")], &[0.07533731953878553, 0.7452527988547144], 1e-7);
    let i = table(&r, "items");
    close(&column(i, 3), &[0.449990393035, 0.594154331416, 0.141192098209, 0.552179179250, -0.238324541553], 1e-9);
    close(&column(i, 4), &[0.279912980421, 0.179263197873, 0.513904761905, 0.243418803419, 0.696894751305], 1e-9);
    assert!(alpha_limits(0.9, 50, 5, 0.95).0 < 0.9);

    // The item that goes the other way is pointed out, and turning it round raises alpha.
    let action = r.assumptions.iter().find(|c| c.key == "direction").and_then(|c| c.action.clone()).unwrap();
    assert_eq!(action.params, json!({ "reversed": ["c5"] }));
    let p = json!({ "columns": names(5), "reversed": ["c5"] });
    // psych::alpha(keys = c(1, 1, 1, 1, -1)).
    close(&[metric(&run!(reliability, &t, p.clone()).unwrap(), "alpha")], &[0.67189798921], 1e-9);
    // First person: 4, 5, 2, 4 and 6, which turned round between 1 and 7 is 2.
    let (rows, columns) = run!(scores, &t, p).unwrap();
    assert_eq!((rows.len(), columns[0][0]), (25, 17.0 / 5.0));
}

#[test]
fn grubbs_statistic_and_p() {
    // Tietjen and Moore's uranium data (NIST handbook, 1.3.5.17.1): G = 2.4687, critical 2.032.
    let u = [199.31, 199.53, 200.19, 200.82, 201.92, 201.95, 202.18, 245.57];
    let (e, p) = grubbs(&u, Side::High, 0.05).unwrap();
    close(&[e.statistic, e.critical, p], &[2.46876461121, 2.032, 1.50131933552e-07], 1e-3);
    // R outliers::grubbs.test, one and two sides and the opposite one.
    let v = [12.1, 11.8, 12.6, 13.0, 12.4, 11.9, 12.2, 14.1, 12.5, 12.3];
    for (side, g, p) in [(Side::High, 2.4244128728, 0.00877726384743), (Side::Both, 2.4244128728, 0.0175545276949), (Side::Low, 1.03903408834, 1.0)] {
        let (e, q) = grubbs(&v, side, 0.05).unwrap();
        close(&[e.statistic, q], &[g, p], 1e-9);
    }
    assert!(grubbs(&[3.0; 6], Side::Both, 0.05).is_none());
}

/// Rosner's 54 values (NIST handbook, 1.3.5.17.3).
const ROSNER: [f64; 54] = [
    -0.25, 0.68, 0.94, 1.15, 1.20, 1.26, 1.26, 1.34, 1.38, 1.43, 1.49, 1.49, 1.55, 1.56, 1.58, 1.65, 1.69, 1.70, 1.76, 1.77, 1.81, 1.91, 1.94, 1.96, 1.99, 2.06, 2.09, 2.10, 2.14, 2.15, 2.23, 2.24, 2.26, 2.35, 2.37, 2.40, 2.47,
    2.54, 2.62, 2.64, 2.90, 2.92, 2.92, 2.93, 3.21, 3.26, 3.30, 3.59, 3.68, 4.30, 4.64, 5.34, 5.42, 6.01,
];

#[test]
fn rosner_published_table() {
    // The handbook cuts its figures at the third decimal.
    let (steps, found) = esd(&ROSNER, 10, 0.05);
    assert_eq!(found, 3);
    let r = [3.118, 2.942, 3.179, 2.810, 2.815, 2.848, 2.279, 2.310, 2.101, 2.067];
    let l = [3.158, 3.151, 3.143, 3.136, 3.128, 3.120, 3.111, 3.103, 3.094, 3.085];
    for (s, (r, l)) in steps.iter().zip(r.iter().zip(l)) {
        assert!((s.statistic - r).abs() < 1.01e-3 && (s.critical - l).abs() < 1.01e-3, "{s:?} {r} {l}");
    }
}

#[test]
fn outliers_are_excluded_with_the_filter() {
    let code: Vec<String> = (1..=54).map(|i| format!("M{i}")).collect();
    let t = Table::new(vec![Column::numeric("x", ROSNER.to_vec()), Column::text("codigo", &code.iter().map(|c| Some(c.as_str())).collect::<Vec<_>>())]);
    let r = run!(outliers, &t, json!({ "column": "x", "method": "esd", "max": 10, "id": "codigo" })).unwrap();
    let list = r.payload["anomalies"].as_array().unwrap();
    assert_eq!(list.iter().map(|a| a["filter"].as_str().unwrap()).collect::<Vec<_>>(), ["codigo<>\"M54\"", "codigo<>\"M53\"", "codigo<>\"M52\""]);
    let action = r.assumptions.iter().find(|c| c.key == "anomalies").and_then(|c| c.action.clone()).unwrap();
    assert_eq!(action.filter.as_deref(), Some("codigo<>\"M54\" & codigo<>\"M53\" & codigo<>\"M52\""));
    // Grubbs hides them: the farthest does not reach its limit, and the search for several is offered.
    let r = run!(outliers, &t, json!({ "column": "x" })).unwrap();
    assert_eq!(metric(&r, "outliers"), 0.0);
    assert!(r.assumptions.iter().any(|c| c.key == "masking" && c.action.is_some()));
    // The rest of a skewed sample is not normal, and it warns.
    let skewed: Vec<f64> = (1..=80).map(|i| (f64::from(i) / 12.0).exp()).collect();
    let r = run!(outliers, &Table::new(vec![Column::numeric("x", skewed)]), json!({ "column": "x", "method": "esd" })).unwrap();
    assert!(r.assumptions.iter().any(|c| c.key == "normality" && c.status == Status::Violated));
}

#[test]
fn outliers_of_each_group() {
    let x = [10.1, 10.3, 9.8, 10.0, 10.2, 15.0, 20.1, 19.8, 20.3, 20.0, 19.9, 20.2, 5.0, 5.0];
    let g: Vec<Option<&str>> = (0..14).map(|i| Some(["a", "b", "c"][usize::from(i > 5) + usize::from(i > 11)])).collect();
    let t = Table::new(vec![Column::numeric("x", x.to_vec()), Column::text("g", &g)]);
    let r = run!(outliers, &t, json!({ "column": "x", "group": "g" })).unwrap();
    assert_eq!(r.payload["anomalies"].as_array().unwrap().len(), 1);
    assert_eq!(r.payload["anomalies"][0]["filter"], "fila()<>6");
    assert!(text(&r).ends_with(" c."));
}

const DOSES: [&[f64]; 4] = [&[23.1, 16.8, 16.0, 20.4, 16.7, 18.2, 20.3, 21.4, 16.8, 22.4], &[16.7, 23.6, 17.3, 18.2, 23.9, 20.8, 19.6, 20.7], &[26.4, 24.8, 24.9, 28.2, 22.9, 23.6, 23.4, 28.5, 28.0], &[23.4, 19.4, 19.0, 22.1, 18.3, 22.0, 21.7]];

fn doses() -> Table {
    let g: Vec<Option<&str>> = DOSES.iter().zip(["T0", "C", "T2", "T3"]).flat_map(|(v, n)| vec![Some(n); v.len()]).collect();
    Table::new(vec![Column::numeric("y", DOSES.concat()), Column::text("g", &g)])
}

#[test]
fn dunnett_after_the_anova() {
    // R multcomp::glht(mcp(f = "Dunnett")), single step; p-values also with scipy.stats.dunnett.
    let r = run!(hypothesis_test, &doses(), json!({ "test": "anova", "value": "y", "group": "g", "control": "T0" })).unwrap();
    let t = table(&r, "post_hoc");
    assert_eq!(t.rows.len(), 3);
    close(&column(t, 2), &[0.89, 6.42333333333, 1.63285714286], 1e-9);
    close(&column(t, 3), &[-1.94654065460, 3.67573465275, -1.31409575262], 2e-4);
    close(&column(t, 4), &[3.72654065460, 9.17093201392, 4.57981003833], 2e-4);
    close(&column(t, 5), &[0.77974354196, 5.80975680210, 1.37697415415], 1e-9);
    let p = column(t, 6);
    assert!((p[0] - 0.78690).abs() < 1e-4 && p[1] < 2e-5 && (p[2] - 0.39916).abs() < 1e-4, "{p:?}");
    // Welch's contrasts of scipy.stats.ttest_ind(equal_var=False), by three.
    let r = run!(hypothesis_test, &doses(), json!({ "test": "anova_welch", "value": "y", "group": "g", "control": "T0" })).unwrap();
    let t = table(&r, "post_hoc");
    close(&column(t, 3), &[-2.5137523036428866, 3.4805542699877723, -1.3385945991735952], 1e-7);
    close(&column(t, 6), &[1.0, 6.527531970978482e-05, 0.47811308146826276], 1e-7);
    // Dunn against the control: ranks of scipy.stats.rankdata, Holm among three.
    let r = run!(hypothesis_test, &doses(), json!({ "test": "kruskal_wallis", "value": "y", "group": "g", "control": "T0" })).unwrap();
    let t = table(&r, "post_hoc");
    close(&column(t, 3), &[0.7174161325461761, 4.003522243420128, 1.0454519126397563], 1e-9);
    close(&column(t, 5), &[2.0 * 0.2958141544826338, 3.0 * 6.240633054823742e-05, 2.0 * 0.2958141544826338], 1e-9);
    assert!(run!(hypothesis_test, &doses(), json!({ "test": "anova", "value": "y", "group": "g", "control": "otro" })).is_err());
}

#[test]
fn dunnett_distribution() {
    // Two-sided 5 % points, integrated in Python with Gauss-Legendre of 400 × 400 points over
    // scipy.stats; Dunnett's (1964) table gives 2.57, 2.54 and 2.58 for the first three.
    for (k, df, d) in [(2, 10.0, 2.568338876152919), (3, 20.0, 2.540349609941154), (5, 60.0, 2.5824956344654426), (9, 30.0, 2.855573325394435)] {
        let q = Dunnett::groups(8, &vec![8; k], df).critical(0.05);
        assert!((q - d).abs() < 1e-7, "{k} {df}: {q}");
    }
    // Any correlations: R mvtnorm::pmvt and qmvt with 17 degrees.
    let l = [[1.0, 0.3, 0.6, 0.1, 0.5], [0.0, 1.0, 0.2, 0.7, 0.1], [0.0, 0.0, 1.0, 0.3, 0.4], [0.0, 0.0, 0.0, 1.0, 0.2], [0.0, 0.0, 0.0, 0.0, 1.0]];
    let v: Vec<Vec<f64>> = (0..5).map(|i| (0..5).map(|j| (0..5).map(|m| l[m][i] * l[m][j]).sum()).collect()).collect();
    let d = Dunnett::new(&v, 17.0);
    for (q, p) in [(2.0, 0.226207913793), (2.6, 0.0760336027781), (3.2, 0.0226807089899)] {
        assert!((d.sf(q) - p).abs() < 2e-4, "{q}: {} {p}", d.sf(q));
    }
    assert!((d.critical(0.05) - 2.81303795975).abs() < 2e-3, "{}", d.critical(0.05));
}
