//! Dispatch of analyses by kind.

use serde::de::DeserializeOwned;
use serde_json::Value;
use stataxis_core::{AnalysisResult, Result, RunContext, StatError, Table};
use stataxis_models::{analysis as models, ts_analysis as series};
use stataxis_optim::{analysis as linear, portfolio, scenarios};
use stataxis_risk::analysis as risk;
use stataxis_stats::analysis as stats;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Data {
    Required,
    Optional,
    None,
}

/// Every analysis with its need for a dataset.
pub const KINDS: [(&str, Data); 16] = [
    ("stats.describe", Data::Required),
    ("stats.normality", Data::Required),
    ("stats.fit_distribution", Data::Required),
    ("stats.hypothesis_test", Data::Required),
    ("stats.correlation", Data::Required),
    ("models.regression", Data::Required),
    ("models.logistic", Data::Required),
    ("models.pca", Data::Required),
    ("models.cluster", Data::Required),
    ("models.decompose", Data::Required),
    ("models.forecast", Data::Required),
    ("models.garch", Data::Required),
    ("risk.monte_carlo", Data::None),
    ("optim.linear", Data::Optional),
    ("optim.portfolio", Data::Optional),
    ("optim.scenarios", Data::Optional),
];

pub fn data_need(kind: &str) -> Result<Data> {
    KINDS.iter().find(|k| k.0 == kind).map(|k| k.1).ok_or_else(|| StatError::invalid(format!("No existe el análisis «{kind}».")))
}

pub fn parse<T: DeserializeOwned>(params: &Value) -> Result<T> {
    T::deserialize(params).map_err(|e| StatError::invalid(format!("Parámetros no válidos: {e}.")))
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
    columns.iter().filter(|c| texts.iter().any(|t| t.contains(c.as_str()))).cloned().collect()
}

/// `payload_of` gives access to stored results, used to link scenarios with a
/// previous simulation.
pub fn execute(kind: &str, params: &Value, table: Option<&Table>, payload_of: &dyn Fn(&str) -> Option<Value>, ctx: &RunContext) -> Result<AnalysisResult> {
    let t = || table.ok_or_else(|| StatError::invalid("Selecciona un conjunto de datos."));
    match kind {
        "stats.describe" => stats::describe(t()?, &parse(params)?),
        "stats.normality" => stats::normality(t()?, &parse(params)?),
        "stats.fit_distribution" => stats::fit_distribution(t()?, &parse(params)?),
        "stats.hypothesis_test" => stats::hypothesis_test(t()?, &parse(params)?),
        "stats.correlation" => stats::correlation(t()?, &parse(params)?),
        "models.regression" => models::regression(t()?, &parse(params)?, ctx),
        "models.logistic" => models::logistic(t()?, &parse(params)?, ctx),
        "models.pca" => models::principal_components(t()?, &parse(params)?, ctx),
        "models.cluster" => models::clustering(t()?, &parse(params)?, ctx),
        "models.decompose" => series::decomposition(t()?, &parse(params)?, ctx),
        "models.forecast" => series::forecast(t()?, &parse(params)?, ctx),
        "models.garch" => series::volatility(t()?, &parse(params)?, ctx),
        "risk.monte_carlo" => risk::monte_carlo(&parse(params)?, ctx),
        "optim.linear" => linear::linear(&parse(params)?, table, ctx),
        "optim.portfolio" => portfolio::portfolio(&parse(params)?, table, ctx),
        "optim.scenarios" => {
            let p: scenarios::ScenarioParams = parse(params)?;
            let percentiles = p.simulation.as_ref().and_then(|s| payload_of(&s.result_id)).and_then(|v| v.get("percentiles").cloned());
            scenarios::scenarios(&p, table, percentiles.as_ref(), ctx)
        }
        _ => Err(StatError::invalid(format!("No existe el análisis «{kind}»."))),
    }
}
