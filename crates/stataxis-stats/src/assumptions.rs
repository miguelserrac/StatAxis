//! Automatic assumption engine: checks, explains and proposes an alternative.

use crate::descriptive::{mean, shape, variance};
use crate::dist::norm_two_sided;
use crate::means::levene;
use crate::normality::recommended;
use stataxis_core::format::{num, p_value};
use stataxis_core::{AssumptionCheck, QuickAction, Status};

type Groups = [(String, Vec<f64>)];

fn check(key: &str, name: &str, status: Status, explanation: String) -> AssumptionCheck {
    AssumptionCheck {
        key: key.into(),
        name: name.into(),
        status,
        statistic: None,
        p_value: None,
        explanation,
        action: None,
    }
}

/// Normality within every group. Departures are tolerated in large samples
/// with moderate skewness thanks to the central limit theorem.
pub fn normality(groups: &Groups, alpha: f64, action: Option<QuickAction>) -> AssumptionCheck {
    let mut worst: Option<(&str, &str, f64, f64, usize, f64)> = None;
    let mut skipped = Vec::new();
    let mut serious = false;
    for (name, g) in groups {
        match recommended(g) {
            Ok((test, r)) => {
                let (skew, kurt) = shape(g);
                if r.p_value < alpha {
                    let robust = g.len() >= 30 && skew.abs() < 1.0 && kurt.abs() < 4.0;
                    serious |= !robust;
                }
                if worst.is_none_or(|w| r.p_value < w.3) {
                    worst = Some((name, test, r.statistic, r.p_value, g.len(), skew));
                }
            }
            Err(_) => skipped.push(name.as_str()),
        }
    }
    let Some((name, test, stat, p, n, skew)) = worst else {
        return check(
            "normality",
            "Normalidad",
            Status::Warn,
            "No hay observaciones suficientes para evaluar la normalidad de los grupos.".into(),
        );
    };
    let label = if groups.len() > 1 { format!(" en «{name}»") } else { String::new() };
    let (status, mut text) = if p >= alpha {
        (
            Status::Ok,
            format!("{test} no detecta desviaciones de la normalidad (menor valor{label}: {}).", p_value(p)),
        )
    } else if serious {
        (
            Status::Violated,
            format!(
                "{test} rechaza la normalidad{label} ({}, n = {n}, asimetría {}). Con esta forma y tamaño la media no resume bien los datos; conviene un contraste por rangos.",
                p_value(p),
                num(skew, 2)
            ),
        )
    } else {
        (
            Status::Warn,
            format!(
                "{test} rechaza la normalidad{label} ({}), pero con n = {n} y asimetría moderada ({}) el contraste de medias sigue siendo aproximadamente válido.",
                p_value(p),
                num(skew, 2)
            ),
        )
    };
    if !skipped.is_empty() {
        text.push_str(&format!(" Sin evaluar por falta de datos: {}.", skipped.join(", ")));
    }
    AssumptionCheck {
        statistic: Some(stat),
        p_value: Some(p),
        action: action.filter(|_| status == Status::Violated),
        ..check("normality", "Normalidad", status, text)
    }
}

/// Equal variances through the Brown-Forsythe test.
pub fn homoscedasticity(groups: &Groups, alpha: f64, action: Option<QuickAction>) -> AssumptionCheck {
    let Ok((f, p)) = levene(groups, true) else {
        return check(
            "homoscedasticity",
            "Homocedasticidad",
            Status::Warn,
            "No se pudo evaluar la igualdad de varianzas: algún grupo tiene muy pocos datos o es constante.".into(),
        );
    };
    let vars: Vec<f64> = groups.iter().map(|g| variance(&g.1)).collect();
    let min = vars.iter().copied().fold(f64::INFINITY, f64::min);
    let ratio = vars.iter().copied().fold(0.0, f64::max) / min;
    let (status, text) = if p >= alpha {
        (
            Status::Ok,
            format!("Brown-Forsythe no detecta diferencias entre varianzas ({}).", p_value(p)),
        )
    } else if ratio < 2.0 {
        (
            Status::Warn,
            format!(
                "Brown-Forsythe detecta varianzas distintas ({}), aunque la razón entre la mayor y la menor es pequeña ({}).",
                p_value(p),
                num(ratio, 1)
            ),
        )
    } else {
        (
            Status::Violated,
            format!(
                "Las varianzas difieren entre grupos (Brown-Forsythe {}; la mayor es {} veces la menor). Un contraste que asume varianzas iguales puede dar un valor p engañoso.",
                p_value(p),
                num(ratio, 1)
            ),
        )
    };
    AssumptionCheck {
        statistic: Some(f),
        p_value: Some(p),
        action: action.filter(|_| status == Status::Violated),
        ..check("homoscedasticity", "Homocedasticidad", status, text)
    }
}

/// Lag-1 autocorrelation of the within-group residuals in file order.
pub fn independence(residuals_in_order: &[f64]) -> AssumptionCheck {
    let n = residuals_in_order.len();
    if n < 10 {
        return check(
            "independence",
            "Independencia",
            Status::Warn,
            "Muestra demasiado corta para comprobar la independencia; depende del diseño del estudio.".into(),
        );
    }
    let m = mean(residuals_in_order);
    let den: f64 = residuals_in_order.iter().map(|v| (v - m).powi(2)).sum();
    let r = residuals_in_order.windows(2).map(|w| (w[0] - m) * (w[1] - m)).sum::<f64>() / den;
    let p = norm_two_sided(r * (n as f64).sqrt());
    let (status, text) = if !r.is_finite() || p >= 0.01 || r.abs() < 0.1 {
        (
            Status::Ok,
            "No hay dependencia apreciable entre filas consecutivas. La independencia real depende de cómo se recogieron los datos.".into(),
        )
    } else {
        (
            Status::Warn,
            format!(
                "Las filas consecutivas están correlacionadas (r₁ = {}). Si los datos son una serie temporal o medidas repetidas, usa un modelo que lo contemple.",
                num(r, 2)
            ),
        )
    };
    AssumptionCheck {
        statistic: r.is_finite().then_some(r),
        p_value: p.is_finite().then_some(p),
        ..check("independence", "Independencia", status, text)
    }
}

pub fn sample_size(groups: &Groups) -> AssumptionCheck {
    let (min, max) = groups
        .iter()
        .fold((usize::MAX, 0), |(a, b), g| (a.min(g.1.len()), b.max(g.1.len())));
    let (status, text) = if min < 5 {
        (
            Status::Violated,
            format!("El grupo más pequeño tiene solo {min} observaciones: los resultados son muy inestables."),
        )
    } else if min < 15 {
        (
            Status::Warn,
            format!("El grupo más pequeño tiene {min} observaciones: la potencia es baja y los supuestos pesan más."),
        )
    } else if max > 4 * min {
        (
            Status::Warn,
            format!("Tamaños muy desequilibrados (de {min} a {max} observaciones): el contraste es más sensible a varianzas distintas."),
        )
    } else {
        (Status::Ok, format!("Tamaño suficiente en todos los grupos (mínimo {min}, máximo {max})."))
    };
    AssumptionCheck {
        statistic: Some(min as f64),
        ..check("sample_size", "Tamaño muestral", status, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dist::norm_quantile;

    fn normal(n: usize, mean: f64, sd: f64) -> Vec<f64> {
        // Deterministic permutation of normal scores, without serial dependence.
        (0..n)
            .map(|i| mean + sd * norm_quantile(((i * 37 % n) as f64 + 0.5) / n as f64))
            .collect()
    }

    #[test]
    fn traffic_light() {
        let action = || Some(QuickAction { label: "x".into(), kind: "k".into(), params: serde_json::Value::Null });
        let ok = vec![("a".to_string(), normal(50, 0.0, 1.0)), ("b".to_string(), normal(50, 1.0, 1.1))];
        assert_eq!(normality(&ok, 0.05, action()).status, Status::Ok);
        let h = homoscedasticity(&ok, 0.05, action());
        assert!(h.status == Status::Ok && h.action.is_none());
        assert_eq!(sample_size(&ok).status, Status::Ok);
        assert_eq!(independence(&ok[0].1).status, Status::Ok);

        let bad = vec![
            ("a".to_string(), normal(40, 0.0, 1.0).iter().map(|v| (2.0 * v).exp()).collect()),
            ("b".to_string(), normal(40, 0.0, 9.0)),
        ];
        let n = normality(&bad, 0.05, action());
        assert!(n.status == Status::Violated && n.action.is_some());
        let trend: Vec<f64> = (0..50).map(f64::from).collect();
        assert_eq!(independence(&trend).status, Status::Warn);
    }

    #[test]
    fn unequal_variances_are_violated() {
        let g = vec![("a".to_string(), normal(41, 0.0, 1.0)), ("b".to_string(), normal(41, 0.0, 6.0))];
        assert_eq!(homoscedasticity(&g, 0.05, None).status, Status::Violated);
    }
}
