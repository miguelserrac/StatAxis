//! Classic forecasts against the values published for R (`HoltWinters` on
//! the airline passengers and the Nile) and against pandas and statsmodels.

use stataxis_models::smoothing::{centred, exponential, medians, project, trailing, weighted, Classic, Projection, SPENCER};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1.0), "{a} != {b}");
}

fn read(s: &str) -> Vec<f64> {
    s.lines().map(|l| l.trim().parse().unwrap()).collect()
}

fn air() -> Vec<f64> {
    read(include_str!("air.csv"))
}

fn nile() -> Vec<f64> {
    read(include_str!("nile.csv"))
}

fn at(p: &Projection, rows: &[usize], mean: &[f64], se: &[f64]) {
    rows.iter().zip(mean).for_each(|(i, w)| close(p.mean[*i], *w, 1e-8));
    rows.iter().zip(se).for_each(|(i, w)| close(p.std_error[*i], *w, 1e-8));
}

#[test]
fn walks_mean_and_trend() {
    let y = nile();
    at(&project(&y, Classic::RandomWalk, 5).unwrap(), &[0, 4], &[740.0, 740.0], &[167.324_640_605, 374.149_270_703]);
    at(&project(&y, Classic::Drift, 5).unwrap(), &[0, 4], &[736.161_616_162, 720.808_080_808], &[168.978_932_883, 385.331_253_265]);
    at(&project(&y, Classic::Mean, 5).unwrap(), &[0, 4], &[919.35, 919.35], &[170.071_533_301, 170.071_533_301]);
    let p = project(&y, Classic::Trend, 5).unwrap();
    at(&p, &[0, 4], &[782.277_575_758, 771.420_354_035], &[153.578_418_919, 153.949_922_372]);
    let (lo, hi) = p.interval(0.95);
    close(lo[0], 477.506_201_699, 1e-8);
    close(hi[4], 1_076.928_964_608, 1e-8);
    at(&project(&air(), Classic::SeasonalNaive(12), 14).unwrap(), &[0, 11, 12], &[417.0, 432.0, 417.0], &[36.315_744_978, 36.315_744_978, 51.358_219_076]);
    at(&project(&y, Classic::MovingAverage(5), 10).unwrap(), &[0, 1, 6, 9], &[767.4; 4], &[153.227_837_24, 156.262_346_423, 191.417_074_977, 210.570_178_044]);
    // The mean of one value is the random walk.
    at(&project(&y, Classic::MovingAverage(1), 5).unwrap(), &[0, 4], &[740.0, 740.0], &[167.324_640_605, 374.149_270_703]);
}

#[test]
fn exponential_smoothing_of_the_nile() {
    // HoltWinters(Nile, gamma = FALSE, beta = FALSE): alpha 0.2465796, a 805.0389.
    let p = project(&nile(), Classic::Exponential, 3).unwrap();
    close(p.parameters[0].1, 0.246_57, 1e-4);
    at(&p, &[], &[], &[]);
    close(p.mean[2], 805.038, 1e-5);
    [144.238_742, 148.558_477, 152.756_104].iter().zip(&p.std_error).for_each(|(w, s)| close(*s, *w, 1e-5));
    let p = project(&air(), Classic::Holt, 3).unwrap();
    close(p.parameters[0].1, 1.0, 1e-6);
    close(p.parameters[1].1, 0.003_186, 1e-3);
}

#[test]
fn holt_winters_of_the_airline() {
    // Published fit: alpha 0.2755925, beta 0.03269295, gamma 0.8707292.
    let p = project(&air(), Classic::HoltWinters { period: 12, multiplicative: true }, 14).unwrap();
    [0.275_59, 0.032_69, 0.870_73].iter().zip(&p.parameters).for_each(|(w, p)| close(p.1, *w, 2e-4));
    let sse = |p: &Projection| air().iter().zip(&p.fitted).filter(|v| v.1.is_finite()).map(|(a, b)| (a - b).powi(2)).sum::<f64>();
    close(sse(&p), 16_570.777_75, 1e-7);
    [(0, 447.055), (11, 465.632), (13, 451.722)].iter().for_each(|(i, w)| close(p.mean[*i], *w, 1e-4));
    let p = project(&air(), Classic::HoltWinters { period: 12, multiplicative: false }, 24).unwrap();
    [0.247_96, 0.034_52, 1.0].iter().zip(&p.parameters).for_each(|(w, p)| close(p.1, *w, 1e-3));
    close(sse(&p), 21_860.184_51, 1e-7);
    [(0, 453.497, 13.017_6), (11, 469.529, 0.0), (13, 466.919, 0.0)].iter().for_each(|(i, w, _)| close(p.mean[*i], *w, 1e-4));
    [(0, 13.017_63), (5, 15.265_23), (12, 23.321_32), (23, 29.095_21)].iter().for_each(|(i, w)| close(p.std_error[*i], *w, 1e-3));
    assert!(project(&nile()[..20], Classic::HoltWinters { period: 12, multiplicative: false }, 3).is_err());
    assert!(project(&[1.0, 2.0, -1.0, 3.0, 2.0, 4.0, 1.0, 5.0], Classic::HoltWinters { period: 2, multiplicative: true }, 3).is_err());
}

#[test]
fn moving_averages() {
    let y = &nile()[..20];
    let two = |v: Vec<f64>, i: usize, j: usize, a: f64, b: f64| {
        close(v[i], a, 1e-9);
        close(v[j], b, 1e-9);
        assert!((i == 0 || v[i - 1].is_nan()) && (j == 19 || v[j + 1].is_nan()));
    };
    two(centred(y, 5), 2, 17, 1122.6, 1007.4);
    two(centred(y, 4), 2, 17, 1118.25, 996.75);
    two(medians(y, 5), 2, 17, 1160.0, 960.0);
    two(trailing(y, &[1.0, 2.0, 3.0, 4.0]), 3, 19, 1116.9, 1021.2);
    two(weighted(y, &SPENCER), 7, 12, 1140.818_75, 1025.475);
    close(exponential(y, 0.3)[19], 1_026.348_133_391_4, 1e-10);
}
