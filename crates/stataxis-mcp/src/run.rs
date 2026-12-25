//! Dispatch of analyses by kind.

use stataxis_core::{t, tf};
use serde::de::DeserializeOwned;
use serde_json::Value;
use stataxis_core::{AnalysisResult, Result, ResultRecord, RunContext, StatError, Table};
use stataxis_models::{analysis as models, anova as factorial, curve, doe, eco_analysis as eco, general, glm, multivariate, selection, subsets, survival, ts_analysis as series};
use stataxis_optim::{analysis as linear, portfolio, scenarios};
use stataxis_risk::{analysis as risk, whatif};
use stataxis_stats::{agreement, analysis as stats, inference, outliers, pivot, plot, power, quality, repeated, samples, tabulation};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Data {
    Required,
    Optional,
    None,
}

/// Every analysis with its need for a dataset.
pub const KINDS: [(&str, Data); 69] = [
    ("stats.describe", Data::Required),
    ("stats.normality", Data::Required),
    ("stats.fit_distribution", Data::Required),
    ("stats.hypothesis_test", Data::Required),
    ("stats.correlation", Data::Required),
    ("stats.repeated", Data::Required),
    ("stats.agreement", Data::Required),
    ("stats.reliability", Data::Required),
    ("stats.outliers", Data::Required),
    ("stats.one_sample", Data::Required),
    ("stats.two_sample", Data::Required),
    ("stats.proportions", Data::Optional),
    ("stats.power", Data::Optional),
    ("stats.precision", Data::Optional),
    ("stats.tabulation", Data::Required),
    ("stats.intervals", Data::Required),
    ("stats.distribution", Data::None),
    ("quality.control", Data::Required),
    ("quality.capability", Data::Required),
    ("quality.gage", Data::Required),
    ("quality.acceptance", Data::None),
    ("quality.life", Data::Required),
    ("quality.survival", Data::Required),
    ("quality.cox", Data::Required),
    ("quality.life_regression", Data::Required),
    ("models.balance", Data::Required),
    ("models.anova", Data::Required),
    ("models.transformations", Data::Required),
    ("models.anova_halves", Data::Required),
    ("models.surface", Data::Required),
    ("models.screening", Data::Required),
    ("models.mixture", Data::Required),
    ("models.taguchi", Data::Required),
    ("models.desirability", Data::Required),
    ("models.selection", Data::Required),
    ("models.simple", Data::Required),
    ("models.polynomial", Data::Required),
    ("models.nonlinear", Data::Required),
    ("models.poisson", Data::Required),
    ("models.probit", Data::Required),
    ("models.robust", Data::Required),
    ("models.subsets", Data::Required),
    ("models.general", Data::Required),
    ("models.compare", Data::None),
    ("models.regression", Data::Required),
    ("models.logistic", Data::Required),
    ("models.pca", Data::Required),
    ("models.factors", Data::Required),
    ("models.discriminant", Data::Required),
    ("models.correspondence", Data::Required),
    ("models.canonical", Data::Required),
    ("models.pls", Data::Required),
    ("models.cluster", Data::Required),
    ("models.decompose", Data::Required),
    ("models.forecast", Data::Required),
    ("models.smoothing", Data::Required),
    ("models.regression_tests", Data::Required),
    ("models.granger", Data::Required),
    ("models.cointegration", Data::Required),
    ("models.var", Data::Required),
    ("models.garch", Data::Required),
    ("risk.monte_carlo", Data::None),
    ("business.pivot", Data::Required),
    ("business.chart", Data::Required),
    ("business.goal_seek", Data::None),
    ("business.sensitivity", Data::None),
    ("optim.linear", Data::Optional),
    ("optim.portfolio", Data::Optional),
    ("optim.scenarios", Data::Optional),
];

pub fn data_need(kind: &str) -> Result<Data> {
    KINDS.iter().find(|k| k.0 == kind).map(|k| k.1).ok_or_else(|| StatError::invalid(tf!("No existe el análisis «{}».", kind)))
}

pub fn parse<T: DeserializeOwned>(params: &Value) -> Result<T> {
    T::deserialize(params).map_err(|e| StatError::invalid(tf!("Parámetros no válidos: {}.", e)))
}

/// Columns mentioned anywhere in the parameters, formulas included.
pub fn mentioned(params: &Value, columns: &[String]) -> Vec<String> {
    fn walk<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::String(s) => out.push(s),
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            Value::Object(o) => o.values().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    walk(params, &mut texts);
    // As a whole word, so that `x` is not found inside `max`.
    let inside = |t: &str, c: &str| {
        let word = |x: Option<char>| x.is_some_and(|x| x.is_alphanumeric() || x == '_');
        !c.is_empty() && t.match_indices(c).any(|(i, _)| !word(t[..i].chars().next_back()) && !word(t[i + c.len()..].chars().next()))
    };
    columns.iter().filter(|c| texts.iter().any(|t| inside(t, c))).cloned().collect()
}

const RESIDUALS: [(&str, &str); 5] = [("residuals", t!("RESIDUOS")), ("fitted", t!("PREDICHOS")), ("standardized", t!("RESIDUOS_EST")), ("leverage", t!("LEVERAGE")), ("cook", t!("COOK"))];

/// Columns that a result can write in its table: key and name.
pub fn savable(r: &ResultRecord) -> Vec<(&'static str, &'static str)> {
    let penalised = r.params.get("method").and_then(Value::as_str).is_some_and(|m| !matches!(m, "ols" | "wls"));
    match r.kind.as_str() {
        "models.regression" if !penalised => RESIDUALS.to_vec(),
        "models.anova" => RESIDUALS.to_vec(),
        "models.logistic" => vec![("fitted", t!("PROBABILIDAD"))],
        "stats.reliability" => vec![("score", t!("PUNTUACION"))],
        "quality.cox" => vec![("linear", t!("PREDICTOR_LINEAL")), ("risk", t!("RIESGO_RELATIVO")), ("martingale", t!("MARTINGALA")), ("deviance", t!("RES_DESVIACION")), ("influence", t!("INFLUENCIA"))],
        "quality.life_regression" => vec![("median", t!("VIDA_MEDIANA")), ("standardized", t!("RESIDUOS_EST")), ("cox_snell", t!("COX_SNELL"))],
        _ => vec![],
    }
}

/// Computes those columns with the rows of the table that they describe.
#[allow(clippy::type_complexity)]
pub fn columns(r: &ResultRecord, table: &Table, ctx: &RunContext) -> Result<(Vec<usize>, Vec<(&'static str, &'static str, Vec<f64>)>)> {
    let names = savable(r);
    let (rows, values) = match r.kind.as_str() {
        "models.regression" if !names.is_empty() => {
            let (d, f) = models::linear_fit(table, &parse(&r.params)?)?;
            (d.rows, vec![f.residuals, f.fitted, f.studentized, f.leverage, f.cooks_distance])
        }
        "models.anova" => factorial::fitted(table, &parse(&r.params)?)?,
        "stats.reliability" => agreement::scores(table, &parse(&r.params)?)?,
        "quality.cox" => survival::cox_analysis::fitted(table, &parse(&r.params)?, ctx)?,
        "quality.life_regression" => survival::aft_analysis::fitted(table, &parse(&r.params)?, ctx)?,
        "models.logistic" => {
            let (rows, p) = models::logistic_probabilities(table, &parse(&r.params)?)?;
            (rows, vec![p])
        }
        _ => return Err(StatError::invalid(t!("Este análisis no genera columnas que guardar."))),
    };
    ctx.check()?;
    Ok((rows, names.into_iter().zip(values).map(|((k, n), v)| (k, n, v)).collect()))
}

/// `payload_of` gives access to stored results, used to link scenarios with a
/// previous simulation.
pub fn execute(kind: &str, params: &Value, table: Option<&Table>, payload_of: &dyn Fn(&str) -> Option<Value>, ctx: &RunContext) -> Result<AnalysisResult> {
    let t = || table.ok_or_else(|| StatError::invalid(t!("Selecciona un conjunto de datos.")));
    match kind {
        "stats.describe" => stats::describe(t()?, &parse(params)?),
        "stats.normality" => stats::normality(t()?, &parse(params)?),
        "stats.fit_distribution" => stats::fit_distribution(t()?, &parse(params)?),
        "stats.hypothesis_test" => stats::hypothesis_test(t()?, &parse(params)?),
        "stats.correlation" => stats::correlation(t()?, &parse(params)?),
        "stats.repeated" => repeated::repeated(t()?, &parse(params)?),
        "stats.agreement" => agreement::kappa(t()?, &parse(params)?),
        "stats.reliability" => agreement::reliability(t()?, &parse(params)?),
        "stats.outliers" => outliers::outliers(t()?, &parse(params)?),
        "stats.intervals" => inference::intervals(t()?, &parse(params)?),
        "stats.distribution" => inference::distribution(&parse(params)?),
        "quality.control" => quality::control::control(t()?, &parse(params)?),
        "quality.capability" => quality::capability::capability(t()?, &parse(params)?),
        "quality.gage" => quality::gage::gage(t()?, &parse(params)?),
        "quality.acceptance" => quality::acceptance::acceptance(&parse(params)?),
        "quality.life" => quality::life::life(t()?, &parse(params)?),
        "quality.survival" => quality::survival::survival(t()?, &parse(params)?),
        "quality.cox" => survival::cox_analysis::cox(t()?, &parse(params)?, ctx),
        "quality.life_regression" => survival::aft_analysis::life_regression(t()?, &parse(params)?, ctx),
        "models.balance" => factorial::balance(t()?, &parse(params)?),
        "models.anova" => factorial::anova(t()?, &parse(params)?, ctx),
        "models.transformations" => factorial::transformations(t()?, &parse(params)?, ctx),
        "models.anova_halves" => factorial::halves(t()?, &parse(params)?, ctx),
        "models.surface" => doe::surface::surface(t()?, &parse(params)?, ctx),
        "models.screening" => doe::screening::screening(t()?, &parse(params)?, ctx),
        "models.mixture" => doe::mixture::mixture(t()?, &parse(params)?, ctx),
        "models.taguchi" => doe::taguchi::taguchi(t()?, &parse(params)?, ctx),
        "models.desirability" => doe::desirability::desirability(t()?, &parse(params)?, ctx),
        "models.simple" => curve::simple(t()?, &parse(params)?, ctx),
        "models.polynomial" => curve::polynomial(t()?, &parse(params)?, ctx),
        "models.nonlinear" => curve::nonlinear(t()?, &parse(params)?, ctx),
        "models.poisson" => glm::poisson(t()?, &parse(params)?, ctx),
        "models.probit" => glm::probit(t()?, &parse(params)?, ctx),
        "models.robust" => glm::robust(t()?, &parse(params)?, ctx),
        "models.subsets" => subsets::subsets(t()?, &parse(params)?, ctx),
        "models.general" => general::general(t()?, &parse(params)?, ctx),
        "models.selection" => selection::selection(t()?, &parse(params)?, ctx),
        "models.compare" => selection::compare(&parse(params)?, payload_of),
        "models.regression" => models::regression(t()?, &parse(params)?, ctx),
        "models.logistic" => models::logistic(t()?, &parse(params)?, ctx),
        "models.pca" => models::principal_components(t()?, &parse(params)?, ctx),
        "models.factors" => multivariate::factors::factor_analysis(t()?, &parse(params)?),
        "models.discriminant" => multivariate::discriminant::discriminant(t()?, &parse(params)?),
        "models.correspondence" => multivariate::correspondence::correspondence(t()?, &parse(params)?),
        "models.canonical" => multivariate::canonical::canonical_correlation(t()?, &parse(params)?),
        "models.pls" => multivariate::partial::partial_least_squares(t()?, &parse(params)?),
        "models.cluster" => models::clustering(t()?, &parse(params)?, ctx),
        "models.decompose" => series::decomposition(t()?, &parse(params)?, ctx),
        "models.forecast" => series::forecast(t()?, &parse(params)?, ctx),
        "models.smoothing" => series::smooth(t()?, &parse(params)?, ctx),
        "models.regression_tests" => eco::regression_tests(t()?, &parse(params)?, ctx),
        "models.granger" => eco::granger(t()?, &parse(params)?, ctx),
        "models.cointegration" => eco::cointegration(t()?, &parse(params)?, ctx),
        "models.var" => eco::vector_autoregression(t()?, &parse(params)?, ctx),
        "models.garch" => series::volatility(t()?, &parse(params)?, ctx),
        "risk.monte_carlo" => risk::monte_carlo(&parse(params)?, ctx),
        "stats.one_sample" => samples::one_sample(t()?, &parse(params)?),
        "stats.two_sample" => samples::two_sample(t()?, &parse(params)?),
        "stats.proportions" => samples::proportions(table, &parse(params)?),
        "stats.power" => power::power(table, &parse(params)?),
        "stats.precision" => power::precision(table, &parse(params)?),
        "stats.tabulation" => tabulation::tabulation(t()?, &parse(params)?),
        "business.pivot" => pivot::pivot(t()?, &parse(params)?, ctx),
        "business.chart" => plot::plot(t()?, &parse(params)?, ctx),
        "business.goal_seek" => whatif::goal_seek(&parse(params)?),
        "business.sensitivity" => whatif::sensitivity(&parse(params)?),
        "optim.linear" => linear::linear(&parse(params)?, table, ctx),
        "optim.portfolio" => portfolio::portfolio(&parse(params)?, table, ctx),
        "optim.scenarios" => {
            let p: scenarios::ScenarioParams = parse(params)?;
            let percentiles = p.simulation.as_ref().and_then(|s| payload_of(&s.result_id)).and_then(|v| v.get("percentiles").cloned());
            scenarios::scenarios(&p, table, percentiles.as_ref(), ctx)
        }
        _ => Err(StatError::invalid(tf!("No existe el análisis «{}».", kind))),
    }
}
