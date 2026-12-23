//! Multivariate methods against scikit-learn, statsmodels, scipy, the
//! `factor_analyzer` and `prince` packages and published tables: the physical
//! measures of Harman, the irises of Fisher and the smokers of Greenacre.

use faer::Mat;
use serde_json::json;
use stataxis_core::{AnalysisResult, Cell, Column, Table};
use stataxis_models::multivariate::canonical::{canonical_correlation, pairs, wilks};
use stataxis_models::multivariate::correspondence::{correspondence, correspondence_map};
use stataxis_models::multivariate::discriminant::{box_m, canonical, discriminant, validated, Priors, Rule};
use stataxis_models::multivariate::factors::{extract, factor_analysis, kmo, most_factors, promax, rotate, Extraction};
use stataxis_models::multivariate::partial::{fit, partial_least_squares, press};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1.0), "{a} != {b}");
}

fn iris() -> (Vec<Vec<f64>>, Vec<usize>) {
    let rows: Vec<Vec<f64>> = include_str!("iris.csv").lines().map(|l| l.split(',').map(|v| v.trim().parse().unwrap()).collect()).collect();
    ((0..4).map(|j| rows.iter().map(|r| r[j]).collect()).collect(), rows.iter().map(|r| r[4] as usize).collect())
}

fn flowers() -> Table {
    let (x, g) = iris();
    let mut cols: Vec<Column> = ["a", "b", "c", "d"].iter().zip(&x).map(|(n, c)| Column::numeric(*n, c.clone())).collect();
    cols.push(Column::text("especie", &g.iter().map(|g| Some(["setosa", "versicolor", "virginica"][*g])).collect::<Vec<_>>()));
    for (n, c) in ["w", "x", "y", "z"].iter().zip(&x) {
        // Thirds of the range, as `pandas.cut` does.
        let (lo, hi) = c.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(*v), r.1.max(*v)));
        let third = |v: f64| if v <= lo + (hi - lo) / 3.0 { "a" } else if v <= lo + 2.0 * (hi - lo) / 3.0 { "b" } else { "c" };
        cols.push(Column::text(*n, &c.iter().map(|v| Some(third(*v))).collect::<Vec<_>>()));
    }
    Table::new(cols)
}

fn harman() -> Mat<f64> {
    let low: [&[f64]; 8] = [
        &[1.0],
        &[0.846, 1.0],
        &[0.805, 0.881, 1.0],
        &[0.859, 0.826, 0.801, 1.0],
        &[0.473, 0.376, 0.38, 0.436, 1.0],
        &[0.398, 0.326, 0.319, 0.329, 0.762, 1.0],
        &[0.301, 0.277, 0.237, 0.327, 0.73, 0.583, 1.0],
        &[0.382, 0.415, 0.345, 0.365, 0.629, 0.577, 0.539, 1.0],
    ];
    Mat::from_fn(8, 8, |i, j| low[i.max(j)][i.min(j)])
}

/// Compares loadings up to the sign and the order of the factors.
fn same(l: &[Vec<f64>], want: &[[f64; 2]; 8], tol: f64) {
    let gap = |a: usize, s: f64, b: usize| l.iter().zip(want).map(|(l, w)| (s * l[a] - w[b]).abs()).fold(0.0, f64::max);
    for b in 0..2 {
        let best = (0..2).flat_map(|a| [gap(a, 1.0, b), gap(a, -1.0, b)]).fold(f64::INFINITY, f64::min);
        assert!(best < tol, "{best}: {l:?}");
    }
}

#[test]
fn factors_of_the_physical_measures() {
    let r = harman();
    let f = extract(&r, 2, Extraction::Ml).unwrap();
    let u = [0.169_767_8, 0.107_067_8, 0.166_167_5, 0.199_417_7, 0.089_118_7, 0.363_705_2, 0.416_346_4, 0.536_733_8];
    f.uniqueness.iter().zip(u).for_each(|(a, b)| close(*a, b, 2e-6));
    // The help of `factanal` in R: chi-square 75.74 on 13 degrees of freedom.
    close((305.0 - 1.0 - 21.0 / 6.0 - 4.0 / 3.0) * f.discrepancy, 75.74, 1e-4);
    // Rotations at the optimum that scipy finds on the angle.
    same(&rotate(&f.loadings, 1.0), &[[0.862_845, 0.292_797], [0.926_201, 0.187_307], [0.894_154, 0.185_260], [0.856_862, 0.257_622], [0.226_817, 0.927_057], [0.189_050, 0.774_955], [0.128_899, 0.753_020], [0.273_447, 0.623_292]], 2e-5);
    same(&rotate(&f.loadings, 0.0), &[[0.864_170, 0.288_864], [0.927_045, 0.183_086], [0.894_989, 0.181_185], [0.858_027, 0.253_717], [0.231_038, 0.926_015], [0.192_578, 0.774_086], [0.132_328, 0.752_425], [0.276_283, 0.622_040]], 2e-5);
    let (l, phi) = promax(&f.loadings).unwrap();
    same(&l, &[[0.871_400, 0.076_721], [0.971_930, -0.058_321], [0.937_025, -0.051_391], [0.874_897, 0.039_473], [-0.015_577, 0.961_877], [-0.013_634, 0.804_221], [-0.073_943, 0.797_184], [0.123_487, 0.611_991]], 2e-5);
    close(phi[(0, 1)].abs(), 0.486_179_7, 2e-6);
    let f = extract(&r, 2, Extraction::Minres).unwrap();
    let u = [0.161_982_6, 0.111_173_6, 0.179_514_9, 0.192_347_1, 0.110_641_1, 0.360_080_0, 0.416_912_1, 0.508_067_0];
    f.uniqueness.iter().zip(u).for_each(|(a, b)| close(*a, b, 2e-6));
    assert_eq!((most_factors(8), most_factors(6), most_factors(4)), (4, 3, 1));
}

#[test]
fn factors_from_rows() {
    let (x, _) = iris();
    let r = Mat::from_fn(4, 4, |i, j| stataxis_stats::correlation::pearson(&x[i], &x[j]));
    close(kmo(&r).unwrap().0, 0.540_076_675, 1e-8);
    let run = |v: serde_json::Value| factor_analysis(&flowers(), &serde_json::from_value(v).unwrap());
    let a = run(json!({ "columns": ["a", "b", "c", "d"], "group": "especie" })).unwrap();
    close(a.assumptions[0].statistic.unwrap(), 706.959_243_023, 1e-8);
    let l: Vec<f64> = (0..4).map(|i| number(&a, "loadings", i, 1)).collect();
    [0.871_65, -0.422_06, 0.997_55, 0.964_71].iter().zip(&l).for_each(|(w, l)| close(*l, *w, 1e-3));
    let a = run(json!({ "columns": ["a", "b", "c", "d"], "factors": 2, "extraction": "components", "rotation": "promax", "group": "especie" })).unwrap();
    assert!(a.charts.len() == 4 && a.tables.iter().any(|t| t.id == "phi"));
    for bad in [json!({ "columns": ["a", "b"] }), json!({ "columns": ["a", "b", "c", "a"] }), json!({ "columns": ["a", "b", "c", "d"], "factors": 2 })] {
        assert!(run(bad).is_err());
    }
}

fn number(r: &AnalysisResult, table: &str, row: usize, col: usize) -> f64 {
    match &r.tables.iter().find(|t| t.id == table).unwrap().rows[row][col] {
        Cell::Num(v) => *v,
        c => panic!("{c:?}"),
    }
}

#[test]
fn discriminant_of_the_irises() {
    let (x, g) = iris();
    let at = |i: usize, j: usize| x[j][i];
    let (v, c, _) = canonical(&at, 4, &g, 3).unwrap();
    close(v[0], 32.191_929_198, 1e-9);
    close(v[1], 0.285_391_043, 1e-9);
    // scikit-learn scales by n instead of n - g.
    let k = (147.0f64 / 150.0).sqrt();
    [-0.837_797_936, -1.550_051_874, 2.223_559_555, 2.838_993_632].iter().zip(&c[0]).for_each(|(w, c)| close(*c, w * k, 1e-8));
    [0.024_346_847, 2.186_496_633, -0.941_382_582, 2.868_012_834].iter().zip(&c[1]).for_each(|(w, c)| close(*c, w * k, 1e-8));
    let rule = Rule::fit(&at, 4, &g, &|_| true, 3, false, Priors::Proportional).unwrap();
    let row = |i: usize| x.iter().map(|c| c[i]).collect::<Vec<f64>>();
    for (i, w) in [(70, 0.253_228_225), (83, 0.143_391_908), (133, 0.729_388_128)] {
        close(rule.posterior(&row(i))[1], w, 1e-8);
    }
    let rule = Rule::fit(&at, 4, &g, &|_| true, 3, true, Priors::Equal).unwrap();
    for (i, w) in [(70, 0.335_944_183), (83, 0.154_348_33), (133, 0.604_961_13)] {
        close(rule.posterior(&row(i))[1], w, 1e-8);
    }
    let hits = |v: Vec<usize>| v.iter().zip(&g).filter(|(a, b)| a == b).count();
    assert_eq!(hits(validated(&at, 4, &g, 3, false, Priors::Proportional).unwrap()), 147);
    assert_eq!(hits(validated(&at, 4, &g, 3, true, Priors::Proportional).unwrap()), 146);
    let (m, chi, _) = box_m(&at, 4, &g, 3).unwrap();
    close(m, 146.663_249_213, 1e-9);
    close(chi, 140.943_049_923, 1e-9);
}

#[test]
fn discriminant_tables() {
    let run = |t: &Table, v: serde_json::Value| discriminant(t, &serde_json::from_value(v).unwrap());
    let r = run(&flowers(), json!({ "columns": ["a", "b", "c", "d"], "group": "especie" })).unwrap();
    close(number(&r, "functions", 0, 4), 0.023_438_631, 1e-6);
    close(number(&r, "functions", 0, 5), 546.115_296_488, 1e-9);
    close(number(&r, "functions", 1, 5), 36.529_664_373, 1e-9);
    close(number(&r, "functions", 1, 3), 0.471_197_019, 1e-9);
    // Published classification functions of the irises.
    for (j, w) in [[23.544_166_723, 23.587_870_496, -16.430_639_023, -17.398_410_782, -86.308_469_974], [15.698_209_076, 7.072_509_837, 5.211_450_934, 6.434_229_200, -72.852_607_401]].iter().enumerate() {
        w.iter().enumerate().for_each(|(i, w)| close(number(&r, "classification", i, j + 1), *w, 1e-8));
    }
    assert_eq!(r.tables.iter().find(|t| t.id == "missed").unwrap().rows.len(), 3);
    // Rows without a group are classified; with two groups there is one function.
    let (x, g) = iris();
    let keep: Vec<usize> = (0..150).filter(|i| g[*i] != 0).collect();
    let mut cols: Vec<Column> = ["a", "b", "c", "d"].iter().zip(&x).map(|(n, c)| Column::numeric(*n, keep.iter().map(|i| c[*i]).collect())).collect();
    cols.push(Column::text("g", &keep.iter().map(|i| if *i == 60 || *i == 120 { None } else { Some(["", "uno", "dos"][g[*i]]) }).collect::<Vec<_>>()));
    let r = run(&Table::new(cols), json!({ "columns": ["a", "b", "c", "d"], "group": "g", "quadratic": true, "priors": "equal" })).unwrap();
    let new = &r.tables[0].rows;
    assert!(new.len() == 2 && new[0][1] == Cell::Text("uno".into()) && new[1][1] == Cell::Text("dos".into()));
    for bad in [json!({ "columns": ["a", "especie"], "group": "especie" }), json!({ "columns": ["a"], "group": "b" }), json!({ "columns": [], "group": "especie" })] {
        assert!(run(&flowers(), bad).is_err());
    }
}

#[test]
fn smokers_of_greenacre() {
    let n: Vec<Vec<f64>> = [[4.0, 2.0, 3.0, 2.0], [4.0, 3.0, 7.0, 4.0], [25.0, 10.0, 12.0, 4.0], [18.0, 24.0, 33.0, 13.0], [10.0, 6.0, 7.0, 2.0]].iter().map(|r| r.to_vec()).collect();
    let m = correspondence_map(&n).unwrap();
    close(m.total, 0.085_189_860_478, 1e-10);
    [0.074_759_106, 0.010_017_181, 0.000_413_574].iter().zip(&m.inertia).for_each(|(w, v)| close(*v, *w, 1e-8));
    let same = |got: &[f64], want: &[f64]| {
        let s = (got[0] * want[0]).signum();
        got.iter().zip(want).for_each(|(g, w)| close(s * g, *w, 1e-8));
    };
    same(&m.coordinates[0][0], &[0.065_768_384, -0.258_958_421, 0.380_594_887, -0.232_951_908, 0.201_089_122]);
    same(&m.coordinates[0][1], &[0.193_737_004, 0.243_304_575, 0.010_659_907, -0.057_743_908, -0.078_911_231]);
    same(&m.coordinates[1][0], &[0.393_308_449, -0.099_455_921, -0.196_320_956, -0.293_775_985]);
    same(&m.coordinates[1][1], &[0.030_492_071, -0.141_064_289, -0.007_359_109, 0.197_765_656]);
    close(m.contribution(0, 0, 2), 0.512_005_549, 1e-8);
    close(m.quality(0, 1, 0), 0.800_336_390, 1e-8);
    // The same table with the sides swapped.
    let t: Vec<Vec<f64>> = (0..4).map(|j| n.iter().map(|r| r[j]).collect()).collect();
    same(&correspondence_map(&t).unwrap().coordinates[1][1], &m.coordinates[0][1]);
    // Grouped in rows with their counts.
    let cell = |f: &dyn Fn(usize, usize) -> &'static str| (0..20).map(|k| Some(f(k / 4, k % 4))).collect::<Vec<_>>();
    let table = Table::new(vec![
        Column::text("puesto", &cell(&|i, _| ["SM", "JM", "SE", "JE", "SC"][i])),
        Column::text("fuma", &cell(&|_, j| ["nada", "poco", "medio", "mucho"][j])),
        Column::numeric("personas", (0..20).map(|k| n[k / 4][k % 4]).collect()),
    ]);
    let run = |v: serde_json::Value| correspondence(&table, &serde_json::from_value(v).unwrap());
    let r = run(json!({ "columns": ["puesto", "fuma"], "count": "personas" })).unwrap();
    close(number(&r, "axes", 0, 2), 0.074_759_106, 1e-8);
    assert!(run(json!({ "columns": ["puesto", "fuma"] })).is_err(), "independent");
    assert!(run(json!({ "columns": ["puesto"] })).is_err());
}

#[test]
fn multiple_correspondences() {
    let r = correspondence(&flowers(), &serde_json::from_value(json!({ "columns": ["w", "x", "y", "z"] })).unwrap()).unwrap();
    close(number(&r, "axes", 0, 1), 0.753_843_262, 1e-8);
    close(number(&r, "axes", 1, 1), 0.521_521_513, 1e-8);
    close(number(&r, "axes", 0, 2), 0.451_303_169, 1e-8);
    close(number(&r, "axes", 1, 2), 0.131_064_768, 1e-8);
    let want = [1.054_665, -0.687_612, -0.670_237, -0.751_858, 0.174_976, 1.329_294, 1.385_392, -0.645_490, -0.748_112, 1.385_392, -0.651_562, -0.740_984];
    let s = number(&r, "categories", 0, 3).signum();
    want.iter().enumerate().for_each(|(i, w)| close(s * number(&r, "categories", i, 3), *w, 1e-6));
}

#[test]
fn canonical_pairs() {
    let (x, _) = iris();
    let z: Vec<Vec<f64>> = x.iter().map(|c| { let (m, s) = (stataxis_stats::descriptive::mean(c), stataxis_stats::descriptive::std_dev(c)); c.iter().map(|v| (v - m) / s).collect() }).collect();
    let p = pairs(&z[..2], &z[2..]).unwrap();
    close(p.correlations[0], 0.940_968_996_976, 1e-10);
    close(p.correlations[1], 0.123_936_881_205, 1e-9);
    let (l, f, d1, d2, _) = wilks(&p.correlations, 0, 150.0, 2.0, 2.0);
    close(l, 0.112_817, 1e-6);
    close(f, 144.337_576, 1e-6);
    assert_eq!((d1, d2), (4.0, 292.0));
    let (l, f, d1, d2, q) = wilks(&p.correlations, 1, 150.0, 2.0, 2.0);
    close(l, 0.984_640, 1e-5);
    close(f, 2.293_196, 1e-6);
    assert_eq!((d1, d2), (1.0, 147.0));
    close(q, 0.132_089, 1e-6);
    // Raw coefficients of statsmodels, with unit sum of squares.
    let sd = |j: usize| stataxis_stats::descriptive::std_dev(&x[j]) * 149.0f64.sqrt();
    let ratio = [p.x[0][0] / sd(0) / 0.087_574_354_751, p.x[0][1] / sd(1) / -0.070_043_625_878, p.y[0][0] / sd(2) / 0.069_563_020_155, p.y[0][1] / sd(3) / -0.056_838_493_205];
    // Both signs may change together, and the scale is the same for all.
    ratio.iter().for_each(|r| close(r.abs(), ratio[0].abs(), 1e-7));
    close(ratio[0].abs() * 149.0f64.sqrt(), 149.0f64.sqrt(), 1e-7);
    let run = |v: serde_json::Value| canonical_correlation(&flowers(), &serde_json::from_value(v).unwrap());
    assert_eq!(run(json!({ "x": ["a", "b"], "y": ["c", "d"], "group": "especie" })).unwrap().charts.len(), 3);
    assert_eq!(run(json!({ "x": ["a", "b", "c"], "y": ["d"] })).unwrap().tables[0].rows.len(), 1);
    assert!(run(json!({ "x": ["a"], "y": ["a", "c"] })).is_err() && run(json!({ "x": [], "y": ["a", "c"] })).is_err());
}

#[test]
fn partial_least_squares_of_the_irises() {
    let (x, _) = iris();
    let f = fit(&x[..3], &x[3..], 3).unwrap();
    for (k, want) in [(1, [0.374_786_852, -0.318_716_492, 0.206_954_479]), (2, [0.314_055_238, -0.001_637_487, 0.270_753_613]), (3, [-0.207_266_074, 0.222_828_544, 0.524_083_115])] {
        f.coefficients(k).unwrap().0[0].iter().zip(want).for_each(|(b, w)| close(*b, w, 1e-8));
    }
    [1.067_065_829, 0.520_057_560, 1.261_313_066].iter().zip(f.importance(2)).for_each(|(w, v)| close(v, *w, 1e-8));
    let e = press(&x[..3], &x[3..], 3, 10).unwrap();
    [12.300_769_372, 10.368_465_057, 5.626_244_861].iter().zip(&e).for_each(|(w, e)| close(e[0], *w, 1e-8));
    // Two responses at once.
    let f = fit(&x[..2], &x[2..], 2).unwrap();
    let (b, _) = f.coefficients(1).unwrap();
    [[1.717_322_334, -1.537_087_416], [0.684_077_562, -0.612_282_850]].iter().zip(&b).for_each(|(w, b)| (0..2).for_each(|i| close(b[i], w[i], 1e-8)));
    let (b, _) = f.coefficients(2).unwrap();
    [[1.775_592_546, -1.338_623_289], [0.723_291_999, -0.478_721_319]].iter().zip(&b).for_each(|(w, b)| (0..2).for_each(|i| close(b[i], w[i], 1e-8)));
    let e = press(&x[..2], &x[2..], 2, 10).unwrap();
    close(e[0][0], 64.721_505_404, 1e-8);
    close(e[1][1], 22.753_161_934, 1e-8);
    let run = |v: serde_json::Value| partial_least_squares(&flowers(), &serde_json::from_value(v).unwrap());
    let r = run(json!({ "x": ["a", "b", "c"], "y": ["d"], "group": "especie" })).unwrap();
    assert!(r.equation.starts_with("d =") && r.tables[0].rows.len() == 3);
    assert!(run(json!({ "x": ["a", "b"], "y": ["c", "d"], "components": 1 })).is_ok());
    for bad in [json!({ "x": ["a"], "y": ["d"] }), json!({ "x": ["a", "d"], "y": ["d"] }), json!({ "x": ["a", "b"], "y": ["d"], "components": 5 })] {
        assert!(run(bad).is_err());
    }
}

#[test]
fn more_variables_than_rows() {
    let col = |j: usize| (0..8).map(|i| ((i * (j + 3)) as f64 * 0.7).sin() + i as f64 * 0.3).collect::<Vec<f64>>();
    let mut cols: Vec<Column> = (0..12).map(|j| Column::numeric(format!("v{j}"), col(j))).collect();
    cols.push(Column::numeric("y", (0..8).map(|i| i as f64 + (i as f64).cos() * 0.1).collect()));
    let names: Vec<String> = (0..12).map(|j| format!("v{j}")).collect();
    assert!(partial_least_squares(&Table::new(cols), &serde_json::from_value(json!({ "x": names, "y": ["y"] })).unwrap()).is_ok());
}
