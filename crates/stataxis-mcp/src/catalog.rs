//! Description and parameters of every analysis, for clients that choose one by
//! name instead of having a tool for each.

use crate::run::{data_need, Data};
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::{json, Value};
use stataxis_core::{t, tf, Result, StatError};
use stataxis_models::{analysis as models, anova as factorial, curve, doe, eco_analysis as eco, general, glm, multivariate, selection, subsets, survival, ts_analysis as series};
use stataxis_optim::{portfolio, problem, scenarios};
use stataxis_risk::{analysis as risk, whatif};
use stataxis_stats::{agreement, analysis as stats, inference, outliers, repeated, pivot, plot, power, quality, samples, tabulation};

pub struct Entry {
    pub kind: &'static str,
    pub about: &'static str,
    schema: fn() -> Value,
}

/// Schema without the keys that say nothing to who fills it in.
fn schema<T: JsonSchema>() -> Value {
    fn clean(v: &mut Value) {
        match v {
            Value::Object(o) => {
                // Inside `properties` the keys are names of parameters.
                for (k, v) in o.iter_mut() {
                    if let (true, Value::Object(p)) = (k == "properties" || k == "$defs", &mut *v) {
                        p.values_mut().for_each(clean);
                    } else {
                        clean(v);
                    }
                }
                if o.contains_key("type") || o.contains_key("$ref") || o.contains_key("anyOf") || o.contains_key("oneOf") || o.contains_key("$defs") {
                    for k in ["$schema", "title", "format"] {
                        o.remove(k);
                    }
                    if o.get("default").is_some_and(Value::is_null) {
                        o.remove("default");
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(clean),
            _ => {}
        }
    }
    let mut v = SchemaGenerator::default().into_root_schema_for::<T>().to_value();
    clean(&mut v);
    v
}

fn entry<T: JsonSchema>(kind: &'static str, about: &'static str) -> Entry {
    Entry { kind, about, schema: schema::<T> }
}

pub fn entries() -> Vec<Entry> {
    vec![
        entry::<stats::DescribeParams>("stats.describe", t!("Descriptivos por columnas y grupos")),
        entry::<stats::NormalityParams>("stats.normality", t!("Contrastes de normalidad")),
        entry::<stats::FitParams>("stats.fit_distribution", t!("Ajuste de distribuciones")),
        entry::<stats::HypothesisParams>("stats.hypothesis_test", t!("Comparación de grupos y tablas de contingencia")),
        entry::<stats::CorrelationParams>("stats.correlation", t!("Matriz de correlación")),
        entry::<repeated::RepeatedParams>("stats.repeated", t!("Medidas repetidas: Friedman, McNemar y Q de Cochran")),
        entry::<agreement::KappaParams>("stats.agreement", t!("Acuerdo entre evaluadores: kappa de Cohen y de Fleiss")),
        entry::<agreement::AlphaParams>("stats.reliability", t!("Fiabilidad de una escala: alfa de Cronbach")),
        entry::<outliers::OutlierParams>("stats.outliers", t!("Valores anómalos: Grubbs y ESD generalizado")),
        entry::<samples::OneSampleParams>("stats.one_sample", t!("Una muestra: t, signos, rangos y varianza")),
        entry::<samples::TwoSampleParams>("stats.two_sample", t!("Dos muestras o pares: medias, medianas y varianzas")),
        entry::<samples::ProportionParams>("stats.proportions", t!("Contrastes de una o dos proporciones")),
        entry::<power::PowerParams>("stats.power", t!("Tamaño de muestra, potencia o efecto mínimo detectable")),
        entry::<power::PrecisionParams>("stats.precision", t!("Tamaño de muestra para un margen de error")),
        entry::<tabulation::TabulationParams>("stats.tabulation", t!("Tablas de frecuencias y cruzadas")),
        entry::<inference::IntervalParams>("stats.intervals", t!("Intervalos de confianza por grupos")),
        entry::<inference::DistributionParams>("stats.distribution", t!("Calculadora de probabilidades y cuantiles")),
        entry::<quality::control::ControlParams>("quality.control", t!("Cartas de control: X̄-R, X̄-S, I-MR, p, np, c, u, EWMA, CUSUM y T²")),
        entry::<quality::capability::CapabilityParams>("quality.capability", t!("Capacidad del proceso: Cp, Cpk, Pp, Ppk, Cpm y PPM")),
        entry::<quality::gage::GageParams>("quality.gage", t!("Estudio R&R de un sistema de medida")),
        entry::<quality::acceptance::AcceptanceParams>("quality.acceptance", t!("Planes de muestreo de aceptación")),
        entry::<quality::life::LifeParams>("quality.life", t!("Fiabilidad: distribuciones de vida con censura y percentiles")),
        entry::<quality::survival::SurvivalParams>("quality.survival", t!("Kaplan-Meier y log-rank")),
        entry::<survival::cox_analysis::CoxParams>("quality.cox", t!("Regresión de Cox: razones de riesgos, riesgos proporcionales y curvas predichas")),
        entry::<survival::aft_analysis::LifeRegressionParams>("quality.life_regression", t!("Regresión de datos de vida: Weibull, exponencial, lognormal y log-logística con covariables, censura y factores de aceleración")),
        entry::<factorial::BalanceParams>("models.balance", t!("Equilibrio de los órdenes aleatorios de un diseño")),
        entry::<factorial::AnovaParams>("models.anova", t!("ANOVA multifactorial con comparaciones de medias")),
        entry::<factorial::AnovaParams>("models.transformations", t!("Comparación de transformaciones de la respuesta del ANOVA")),
        entry::<factorial::HalvesParams>("models.anova_halves", t!("ANOVA de las dos mitades del experimento")),
        entry::<doe::surface::SurfaceParams>("models.surface", t!("Superficie de respuesta con óptimo")),
        entry::<doe::screening::ScreeningParams>("models.screening", t!("Efectos de un diseño de cribado o factorial")),
        entry::<doe::mixture::MixtureParams>("models.mixture", t!("Modelos de mezclas")),
        entry::<doe::taguchi::TaguchiParams>("models.taguchi", t!("Análisis de Taguchi con razón señal/ruido")),
        entry::<doe::desirability::DesirabilityParams>("models.desirability", t!("Optimización de varias respuestas por deseabilidad")),
        entry::<selection::SelectionParams>("models.selection", t!("Selección de variables paso a paso")),
        entry::<curve::SimpleParams>("models.simple", t!("Regresión simple con 27 curvas")),
        entry::<curve::PolynomialParams>("models.polynomial", t!("Regresión polinomial")),
        entry::<curve::NonlinearParams>("models.nonlinear", t!("Regresión no lineal con una ecuación propia")),
        entry::<glm::PoissonParams>("models.poisson", t!("Regresión de Poisson")),
        entry::<glm::ProbitParams>("models.probit", t!("Regresión probit")),
        entry::<glm::RobustParams>("models.robust", t!("Regresión robusta")),
        entry::<subsets::SubsetsParams>("models.subsets", t!("Regresión con todos los subconjuntos")),
        entry::<general::GeneralParams>("models.general", t!("Modelo lineal general: ANCOVA, anidados y medidas repetidas")),
        entry::<selection::CompareParams>("models.compare", t!("Comparación de modelos ya calculados")),
        entry::<models::RegressionParams>("models.regression", t!("Regresión lineal múltiple y regularizada")),
        entry::<models::LogisticParams>("models.logistic", t!("Regresión logística")),
        entry::<models::PcaParams>("models.pca", t!("Componentes principales")),
        entry::<multivariate::factors::FactorParams>("models.factors", t!("Análisis factorial con rotación")),
        entry::<multivariate::discriminant::DiscriminantParams>("models.discriminant", t!("Análisis discriminante")),
        entry::<multivariate::correspondence::CorrespondenceParams>("models.correspondence", t!("Correspondencias simples y múltiples")),
        entry::<multivariate::canonical::CanonicalParams>("models.canonical", t!("Correlación canónica")),
        entry::<multivariate::partial::PlsParams>("models.pls", t!("Mínimos cuadrados parciales (PLS)")),
        entry::<models::ClusterParams>("models.cluster", t!("Clustering")),
        entry::<series::DecomposeParams>("models.decompose", t!("Descomposición de una serie temporal")),
        entry::<series::ForecastParams>("models.forecast", t!("Pronóstico con comparación automática de modelos")),
        entry::<series::SmoothParams>("models.smoothing", t!("Medias móviles y otros suavizados")),
        entry::<eco::RegressionTestsParams>("models.regression_tests", t!("White, Breusch-Godfrey, RESET, CUSUM y Chow")),
        entry::<eco::GrangerParams>("models.granger", t!("Causalidad de Granger")),
        entry::<eco::CointegrationParams>("models.cointegration", t!("Cointegración de Engle-Granger y Johansen")),
        entry::<eco::VarParams>("models.var", t!("Modelo VAR con respuestas a impulsos")),
        entry::<series::GarchParams>("models.garch", t!("Volatilidad GARCH(1,1)")),
        entry::<risk::RiskParams>("risk.monte_carlo", t!("Simulación de Monte Carlo")),
        entry::<pivot::PivotParams>("business.pivot", t!("Tabla dinámica")),
        entry::<plot::PlotParams>("business.chart", t!("Gráfico libre a partir de columnas")),
        entry::<whatif::GoalParams>("business.goal_seek", t!("Buscar objetivo en un modelo con ecuaciones")),
        entry::<whatif::SensitivityParams>("business.sensitivity", t!("Tabla de sensibilidad de un modelo con ecuaciones")),
        entry::<problem::LinearParams>("optim.linear", t!("Optimización lineal y entera")),
        entry::<portfolio::PortfolioParams>("optim.portfolio", t!("Cartera óptima de Markowitz")),
        entry::<scenarios::ScenarioParams>("optim.scenarios", t!("Un modelo de optimización en varios escenarios")),
    ]
}

/// The list of analyses, or everything needed to run one of them.
pub fn catalog(kind: Option<&str>, search: Option<&str>) -> Result<Value> {
    let all = entries();
    if let Some(kind) = kind.map(str::trim).filter(|k| !k.is_empty()) {
        let e = all.iter().find(|e| e.kind == kind).ok_or_else(|| StatError::invalid(tf!("No existe el análisis «{}».", kind)))?;
        let need = match data_need(kind)? {
            Data::Required => "required",
            Data::Optional => "optional",
            Data::None => "none",
        };
        return Ok(json!({ "kind": e.kind, "about": e.about, "dataset": need, "params_schema": (e.schema)() }));
    }
    let wanted = search.unwrap_or_default().trim().to_lowercase();
    // The description is compared in both languages.
    let matches = |e: &&Entry| {
        wanted.is_empty()
            || e.kind.contains(&wanted)
            || [stataxis_core::i18n::Lang::Es, stataxis_core::i18n::Lang::En].iter().any(|l| stataxis_core::i18n::render(e.about, *l).to_lowercase().contains(&wanted))
    };
    Ok(json!({ "analyses": all.iter().filter(matches).map(|e| json!([e.kind, e.about])).collect::<Vec<_>>() }))
}
