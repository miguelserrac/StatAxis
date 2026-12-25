//! Survival models against the R package `survival` 3.x with the synthetic
//! table `survival.csv`: tied times, late entries, strata and repeated subjects.

use stataxis_core::RunContext;
use stataxis_models::survival::aft::{Data as LifeData, Family, Life};
use stataxis_models::survival::cox::{deviance_residual, quantile, Data, Fit, Ties, Transform};

struct Rows {
    id: Vec<usize>,
    start: Vec<f64>,
    stop: Vec<f64>,
    event: Vec<bool>,
    age: Vec<f64>,
    treatment: Vec<String>,
    site: Vec<String>,
    mark: Vec<f64>,
}

fn rows() -> Rows {
    let lines: Vec<Vec<&str>> = include_str!("survival.csv").lines().skip(1).map(|l| l.split(',').collect()).collect();
    let number = |k: usize| lines.iter().map(|l| l[k].parse().unwrap()).collect::<Vec<f64>>();
    let text = |k: usize| lines.iter().map(|l| l[k].to_string()).collect();
    Rows { id: number(0).iter().map(|v| *v as usize - 1).collect(), start: number(1), stop: number(2), event: number(3).iter().map(|v| *v == 1.0).collect(), age: number(4), treatment: text(5), site: text(6), mark: number(7) }
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1.0), "{a} != {b}");
}
fn all(a: &[f64], b: &[f64], tol: f64) {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).for_each(|(a, b)| close(*a, *b, tol));
}

/// Age, treatments B and C, and mark; optionally with late entries.
fn simple(r: &Rows, late: bool, ties: Ties) -> Data {
    let n = r.stop.len();
    let x = (0..n).flat_map(|i| [r.age[i] - 60.0, f64::from(r.treatment[i] == "B"), f64::from(r.treatment[i] == "C"), r.mark[i]]).collect();
    Data { start: if late { r.start.clone() } else { vec![f64::NEG_INFINITY; n] }, stop: r.stop.clone(), event: r.event.clone(), stratum: vec![0; n], x, p: 4, owner: (0..n).collect(), ties }
}

fn tests(d: &Data, f: &Fit, t: Transform) -> Vec<f64> {
    let g = t.values(d, f).unwrap();
    d.proportionality(f, &g, &[vec![0], vec![1, 2], vec![3], vec![0, 1, 2, 3]]).into_iter().map(Option::unwrap).collect()
}

#[test]
fn cox_with_efron_ties() {
    let r = rows();
    let d = simple(&r, false, Ties::Efron);
    let f = d.fit(&RunContext::new(1)).unwrap();
    // coxph(Surv(tiempo, estado) ~ edad + trat + marca)
    all(&f.beta, &[0.059923579091, -0.590227011473, -0.252802326999, 0.486729443454], 1e-9);
    all(&f.errors(), &[0.01504911067, 0.34277618330, 0.31923793117, 0.15047995093], 1e-9);
    close(f.null, -224.38226826, 1e-10);
    close(f.log_likelihood, -210.98635540, 1e-10);
    close(f.score, 26.058615805, 1e-9);
    close(f.wald(&f.covariance, &[0, 1, 2, 3]).unwrap().0, 24.543435473, 1e-9);
    let (c, se) = d.concordance(&f, &d.owner).unwrap();
    close(c, 0.702766531714, 1e-11);
    close(se, 0.037581544032, 1e-9);
    let (m, l) = d.residuals(&f);
    all(&m[..6], &[0.34100548266, 0.91692237129, -1.80181955042, 0.63943057423, -0.14741890260, 0.66854574988], 1e-9);
    let dev: Vec<f64> = (0..3).map(|i| deviance_residual(m[i], f64::from(r.event[i]))).collect();
    all(&dev, &[0.38996046344, 1.77260116852, -1.24221616867], 1e-9);
    let b: Vec<f64> = (0..4).flat_map(|j| (0..3).map(|i| (0..4).map(|k| l[i][k] * f.covariance[k][j]).sum::<f64>()).collect::<Vec<_>>()).collect();
    all(&b, &[7.6039178818e-05, -3.2154679358e-03, -6.7535804066e-03, -1.7456575261e-02, 1.1754744870e-02, 2.0712947427e-02, -2.3653460778e-02, 6.3438628495e-02, -3.2195070001e-02, 2.6773818683e-03, 6.5596815904e-03, 1.5943488038e-02], 1e-9);
    // cox.zph with every transformation: age, treatment, mark and global.
    all(&tests(&d, &f, Transform::Km), &[0.43631930027, 3.83777277818, 1.05320338112, 4.52464443931], 1e-7);
    all(&tests(&d, &f, Transform::Identity), &[0.43435757119, 5.81721828549, 0.84940411459, 6.59213261818], 1e-7);
    all(&tests(&d, &f, Transform::Rank), &[0.49884769215, 3.82169540171, 1.02934906983, 4.51275475007], 1e-7);
    all(&tests(&d, &f, Transform::Log), &[0.25135646396, 2.66472822854, 1.57201981485, 3.90015816221], 1e-7);
    // survfit for age 70, treatment C and mark 1, with log-log limits.
    let s = f.curve(&f.covariance, 0, |_| vec![10.0, 0.0, 1.0, 1.0]);
    let at: Vec<[f64; 3]> = [5.0, 10.0, 15.0].iter().map(|t| s.at(s.when(*t).unwrap(), quantile(0.95))).collect();
    all(&at.iter().map(|a| a[0]).collect::<Vec<_>>(), &[0.366589036473, 0.113276789354, 0.054056686671], 1e-9);
    all(&at.iter().map(|a| a[1]).collect::<Vec<_>>(), &[0.1680675680942, 0.0224577194009, 0.0061513895645], 1e-9);
    all(&at.iter().map(|a| a[2]).collect::<Vec<_>>(), &[0.56854337742, 0.28664152978, 0.18784066708], 1e-9);
}

#[test]
fn cox_with_breslow_ties() {
    let r = rows();
    let d = simple(&r, false, Ties::Breslow);
    let f = d.fit(&RunContext::new(1)).unwrap();
    all(&f.beta, &[0.057819058126, -0.534908231348, -0.229400260125, 0.458028336088], 1e-9);
    all(&f.errors(), &[0.015105705418, 0.341724873153, 0.318695403180, 0.149431669156], 1e-9);
    all(&[f.null, f.log_likelihood, f.score], &[-226.69341003, -214.44186175, 23.840957245], 1e-9);
    all(&d.residuals(&f).0[..6], &[0.34115460613, 0.89165886037, -1.63305619951, 0.56133552139, -0.12461590216, 0.60073429530], 1e-9);
    all(&tests(&d, &f, Transform::Km), &[0.46074128046, 3.55995144105, 0.99381014029, 4.20757320475], 1e-7);
    let s = f.curve(&f.covariance, 0, |_| vec![10.0, 0.0, 1.0, 1.0]);
    let at: Vec<[f64; 3]> = [5.0, 10.0, 15.0].iter().map(|t| s.at(s.when(*t).unwrap(), quantile(0.95))).collect();
    all(&at.iter().map(|a| a[0]).collect::<Vec<_>>(), &[0.405971912224, 0.138659947092, 0.068740202404], 1e-9);
    all(&at.iter().map(|a| a[1]).collect::<Vec<_>>(), &[0.2031299429299, 0.0321289042194, 0.0093063913592], 1e-9);
}

#[test]
fn cox_with_late_entries_strata_and_interactions() {
    let r = rows();
    let mut d = simple(&r, true, Ties::Efron);
    let n = d.n();
    d.x = (0..n).flat_map(|i| { let v = d.row(i); [v[0], v[1], v[2], v[3], r.age[i] * v[1], r.age[i] * v[2]] }).collect();
    d.p = 6;
    d.stratum = r.site.iter().map(|s| usize::from(s == "sur")).collect();
    let f = d.fit(&RunContext::new(1)).unwrap();
    // coxph(Surv(inicio, tiempo, estado) ~ edad * trat + marca + strata(centro))
    all(&f.beta, &[0.086561832861, 0.930768555430, 0.915467069596, 0.504629772140, -0.024944275295, -0.018365068823], 1e-8);
    all(&f.errors(), &[0.036298040775, 2.711020096893, 2.528761786856, 0.151972233826, 0.044484282596, 0.040998372098], 1e-8);
    all(&[f.null, f.log_likelihood, f.score], &[-181.32523787, -165.45060924, 32.766533991], 1e-9);
    let (c, se) = d.concordance(&f, &d.owner).unwrap();
    all(&[c, se], &[0.723143475126, 0.035782326657], 1e-9);
    all(&d.residuals(&f).0[..6], &[0.63103428753, 0.86175955630, -1.35855426904, 0.86590633720, -0.53609876465, 0.32127701032], 1e-8);
    let groups = [vec![0], vec![1, 2], vec![3], vec![4, 5], vec![0, 1, 2, 3, 4, 5]];
    for (t, expected) in [
        (Transform::Km, [0.50691115244, 1.77758552418, 0.36158029188, 1.55417465921, 3.72770888826]),
        (Transform::Identity, [0.60256064848, 3.22745311606, 0.18953666994, 3.17809944094, 4.84940131087]),
        (Transform::Rank, [0.55510019710, 1.95875438080, 0.38711797607, 1.71909896853, 4.02571795813]),
        (Transform::Log, [0.30347099874, 1.09653114500, 0.72117359353, 0.79944659519, 4.06693497796]),
    ] {
        let g = t.values(&d, &f).unwrap();
        all(&d.proportionality(&f, &g, &groups).into_iter().map(Option::unwrap).collect::<Vec<_>>(), &expected, 1e-6);
    }
    let s = f.curve(&f.covariance, 1, |_| vec![10.0, 0.0, 1.0, 1.0, 0.0, 70.0]);
    let at: Vec<[f64; 3]> = [5.0, 10.0, 15.0].iter().map(|t| s.at(s.when(*t).unwrap(), quantile(0.95))).collect();
    all(&at.iter().map(|a| a[0]).collect::<Vec<_>>(), &[0.55603342979, 0.20267360489, 0.10584971906], 1e-8);
    all(&at.iter().map(|a| a[1]).collect::<Vec<_>>(), &[0.262226175123, 0.043345098443, 0.013625003883], 1e-8);
}

#[test]
fn cox_with_robust_errors_and_effects_that_change() {
    let r = rows();
    let d = simple(&r, true, Ties::Efron);
    let f = d.fit(&RunContext::new(1)).unwrap();
    // coxph(..., cluster = id)
    let l = d.collapse(&d.residuals(&f).1, &r.id);
    let robust: Vec<f64> = (0..4).map(|j| l.iter().map(|s| (0..4).map(|k| s[k] * f.covariance[k][j]).sum::<f64>().powi(2)).sum::<f64>().sqrt()).collect();
    all(&robust, &[0.013600259144, 0.346162383582, 0.337505842980, 0.166009805572], 1e-9);
    let (c, se) = d.concordance(&f, &r.id).unwrap();
    all(&[c, se], &[0.701604278075, 0.040517169044], 1e-9);
    // survSplit at every event and marca:log(tiempo).
    let mut s = d.split(100_000).unwrap();
    s.x = (0..s.n()).flat_map(|i| { let v = s.row(i); [v[0], v[1], v[2], v[3], v[3] * s.stop[i].ln()] }).collect();
    s.p = 5;
    let f = s.fit(&RunContext::new(1)).unwrap();
    all(&f.beta, &[0.05807026324, -0.63265559545, -0.23378202015, 0.95738143523, -0.26214049510], 1e-8);
    all(&f.errors(), &[0.015119419571, 0.346262880195, 0.322595839471, 0.382394891965, 0.197452417434], 1e-8);
    close(f.log_likelihood, -207.91587165, 1e-10);
}

#[test]
fn cox_of_the_leukaemia_trial() {
    // Freireich et al. (1963), as in Cox (1972): weeks in remission with
    // placebo and with 6-MP. R: coxph(Surv(t, e) ~ g), both methods for ties.
    let placebo = [1., 1., 2., 2., 3., 4., 4., 5., 5., 8., 8., 8., 8., 11., 11., 12., 12., 15., 17., 22., 23.];
    let drug = [(6., true), (6., true), (6., true), (7., true), (10., true), (13., true), (16., true), (22., true), (23., true), (6., false), (9., false), (10., false), (11., false), (17., false), (19., false), (20., false), (25., false), (32., false), (32., false), (34., false), (35., false)];
    let all: Vec<(f64, bool, f64)> = placebo.iter().map(|t| (*t, true, 1.0)).chain(drug.iter().map(|(t, e)| (*t, *e, 0.0))).collect();
    for (ties, beta, se) in [(Ties::Efron, 1.57213, 0.41240), (Ties::Breslow, 1.50919, 0.40956)] {
        let d = Data { start: vec![f64::NEG_INFINITY; 42], stop: all.iter().map(|a| a.0).collect(), event: all.iter().map(|a| a.1).collect(), stratum: vec![0; 42], x: all.iter().map(|a| a.2).collect(), p: 1, owner: (0..42).collect(), ties };
        let f = d.fit(&RunContext::new(1)).unwrap();
        close(f.beta[0], beta, 1e-5);
        close(f.errors()[0], se, 1e-5);
    }
}

/// Age, treatments B and C, and mark, after the constant.
fn lives(r: &Rows, y: Vec<Life>) -> LifeData {
    let n = y.len();
    let x = (0..n).flat_map(|i| [1.0, r.age[i], f64::from(r.treatment[i] == "B"), f64::from(r.treatment[i] == "C"), r.mark[i]]).collect();
    LifeData { y, x, p: 5, scale: vec![0; n] }
}

/// Distribution, coefficients, scale, errors, log-likelihoods without and
/// with covariates, and logarithms of three percentiles with their errors.
type Reference<'a> = (Family, [f64; 5], f64, &'a [f64], [f64; 2], [f64; 3], [f64; 3]);

fn compare(d: &LifeData, references: &[Reference], percentiles: bool) {
    let ctx = RunContext::new(1);
    for (family, beta, scale, se, l, q, qse) in references {
        let f = d.fit(*family, &ctx).unwrap();
        all(&f.beta, beta, 1e-8);
        close(f.sigma(), *scale, 1e-9);
        all(&(0..se.len()).map(|j| f.error(j)).collect::<Vec<_>>(), se, 1e-8);
        close(d.select(&[0]).fit(*family, &ctx).unwrap().log_likelihood, l[0], 1e-9);
        close(f.log_likelihood, l[1], 1e-9);
        if percentiles {
            // Age 70, treatment C and mark 1.
            for (k, p) in [0.1, 0.5, 0.9].into_iter().enumerate() {
                let v = f.percentile(&[1.0, 70.0, 0.0, 1.0, 1.0], p, 1.0);
                close(v[0].ln(), q[k], 1e-8);
                close((v[2] / v[0]).ln(), qse[k], 1e-8);
            }
        }
    }
}

#[test]
fn life_regression_with_censored_units() {
    let r = rows();
    let y = (0..r.stop.len()).map(|i| if r.event[i] { Life::Exact(r.stop[i].ln()) } else { Life::Right(r.stop[i].ln()) }).collect();
    let mut d = lives(&r, y);
    // survreg(Surv(tiempo, estado) ~ edad + trat + marca, dist = ...)
    compare(&d, &[
        (Family::Weibull, [4.896760812439, -0.040769286607, 0.357722944285, 0.195111515338, -0.322841346392], 0.67479205082, &[0.5958402408594, 0.0094889602683, 0.2263829568446, 0.2139731286060, 0.1012700426693, 0.1007255392955], [-218.48624411, -204.71704295], [0.39665093499, 1.66786091356, 2.47797938308], [0.25636064148, 0.18749005853, 0.18104895556]),
        (Family::Exponential, [5.293152370721, -0.047027668092, 0.446676474850, 0.214316272932, -0.402705062597], 1.0, &[0.879392117397, 0.013937850194, 0.333545919249, 0.314021339817, 0.143345653200], [-221.06642013, -211.00467763], [-0.43754051272, 1.44631389401, 2.64685925984], [0.26478127638, 0.26478127638, 0.26478127638]),
        (Family::Lognormal, [4.492016653840, -0.041118279145, 0.463954873082, 0.327466365226, -0.339138716901], 0.81856266829, &[0.653068554509, 0.010463081115, 0.234737816367, 0.229211718704, 0.099717737668, 0.093541358885], [-215.61814194, -201.83001796], [0.55303449296, 1.60206476200, 2.65109503105], [0.21983344743, 0.19756487490, 0.22134839646]),
        (Family::Loglogistic, [4.51864246076, -0.04162464031, 0.46570959253, 0.33990132529, -0.32455043941], 0.48279957267, &[0.669361254042, 0.010612065186, 0.244583463279, 0.236306010380, 0.104060172021, 0.105457114064], [-216.98571476, -203.21625547], [0.55944943796, 1.62026852496, 2.68108761197], [0.23341313984, 0.20244636110, 0.22916712163]),
    ], true);
    // One scale for each treatment: ... + strata(trat).
    d.scale = r.treatment.iter().map(|t| match t.as_str() { "A" => 0, "B" => 1, _ => 2 }).collect();
    let f = d.fit(Family::Weibull, &RunContext::new(1)).unwrap();
    all(&f.tau.iter().map(|t| t.exp()).collect::<Vec<_>>(), &[0.79085429107, 0.64179091627, 0.60530291602], 1e-8);
    close(f.log_likelihood, -204.03859409965, 1e-10);
}

#[test]
fn life_regression_with_every_kind_of_censoring() {
    let r = rows();
    let y: Vec<Life> = include_str!("lives.csv")
        .lines()
        .skip(1)
        .map(|l| {
            let v: Vec<Option<f64>> = l.split(',').skip(1).take(2).map(|v| v.parse::<f64>().ok().map(f64::ln)).collect();
            match (v[0], v[1]) {
                (Some(a), Some(b)) if a == b => Life::Exact(a),
                (Some(a), Some(b)) => Life::Interval(a, b),
                (None, Some(b)) => Life::Left(b),
                (Some(a), None) => Life::Right(a),
                _ => unreachable!(),
            }
        })
        .collect();
    assert!(y.iter().any(|l| matches!(l, Life::Left(_))) && y.iter().any(|l| matches!(l, Life::Interval(..))));
    // survreg(Surv(desde, hasta, type = "interval2") ~ edad + trat + marca)
    compare(&lives(&r, y), &[
        (Family::Weibull, [5.084599645379, -0.044895363148, 0.342043373708, 0.216675856094, -0.383754803701], 0.86192475466, &[0.782027724342, 0.012524014216, 0.292438627022, 0.276467231404, 0.131011443144, 0.121486969110], [-163.65618828, -153.49872468], [0.0; 3], [0.0; 3]),
        (Family::Exponential, [5.264395327991, -0.047917847292, 0.372341648030, 0.232163696569, -0.421546711264], 1.0, &[0.893374575126, 0.014255037485, 0.338113144818, 0.319312560385, 0.146785050591], [-163.67250196, -154.19134541], [0.0; 3], [0.0; 3]),
        (Family::Lognormal, [4.608823611781, -0.045207025407, 0.418826878712, 0.387567984477, -0.382350561276], 0.9881078931, &[0.817660233584, 0.013202786086, 0.296472937009, 0.288050866173, 0.125657693257, 0.114787940107], [-162.45045908, -152.16411188], [0.0; 3], [0.0; 3]),
        (Family::Loglogistic, [4.58247012232, -0.04486619732, 0.40792087744, 0.40391788933, -0.38054149683], 0.59705425563, &[0.840401340464, 0.013496714106, 0.310729352774, 0.298583182171, 0.133142726749, 0.125388862148], [-163.05611507, -152.89035875], [0.0; 3], [0.0; 3]),
    ], false);
}
