//! Ready-to-run models.

use stataxis_core::t;
use crate::analysis::{Goal, RiskOutput, RiskParams};
use crate::input::InputDistribution as D;
use crate::model::{Correlations, Equation, RiskInput};
use crate::sampling::SamplingMethod;

/// Discounted cash flow of an industrial project over eight years, consistent
/// with the `dcf_proyecto_industrial` sample (monthly figures).
pub fn industrial_dcf() -> RiskParams {
    const YEARS: usize = 8;
    let input = |name: &str, distribution: D| RiskInput { name: name.into(), distribution };
    let eq = |name: String, expression: String| Equation { name, expression };
    let mut equations = vec![
        eq("impuesto".into(), "0.25".into()),
        eq("amortizacion".into(), format!("inversion / {YEARS}")),
        eq("circulante".into(), "0.08 * 12 * volumen * precio_venta".into()),
    ];
    for t in 1..=YEARS {
        let year = t - 1;
        equations.push(eq(
            format!("margen_{t}"),
            format!(
                "12 * (volumen * (1 + crecimiento)^{year} * (precio_venta - coste_variable_unitario) - coste_fijo * (1 + inflacion_costes)^{year})"
            ),
        ));
        equations.push(eq(format!("resultado_{t}"), format!("(margen_{t} - amortizacion) * (1 - impuesto)")));
        let recovery = if t == YEARS { " + circulante" } else { "" };
        equations.push(eq(format!("flujo_{t}"), format!("resultado_{t} + amortizacion{recovery}")));
    }
    let list = |p: &str| (1..=YEARS).map(|t| format!("{p}_{t}")).collect::<Vec<_>>().join(", ");
    let flows = format!("-inversion - circulante, {}", list("flujo"));
    equations.push(eq("beneficio_neto".into(), format!("sum({})", list("resultado"))));
    equations.push(eq("flujo_caja_total".into(), format!("sum({flows})")));
    equations.push(eq("van".into(), format!("npv(coste_capital, {flows})")));
    equations.push(eq("tir".into(), format!("irr({flows})")));
    equations.push(eq("tirm".into(), format!("mirr(coste_capital, coste_capital, {flows})")));
    equations.push(eq("payback".into(), format!("payback({flows})")));
    let output = |name: &str, label: &str, threshold: Option<f64>, goal: Goal| RiskOutput { name: name.into(), label: Some(label.into()), threshold, goal };
    RiskParams {
        inputs: vec![
            input("precio_venta", D::Normal { mean: 118.0, std: 7.0 }),
            input("volumen", D::Triangular { min: 8_200.0, mode: 10_400.0, max: 12_200.0 }),
            input("coste_variable_unitario", D::Lognormal { mu: 4.155, sigma: 0.06 }),
            input("coste_fijo", D::Pert { min: 195_000.0, mode: 212_000.0, max: 245_000.0 }),
            input("crecimiento", D::Normal { mean: 0.015, std: 0.012 }),
            input("inflacion_costes", D::Uniform { min: 0.015, max: 0.035 }),
            input("inversion", D::Pert { min: 13_000_000.0, mode: 14_500_000.0, max: 19_000_000.0 }),
            input("coste_capital", D::Triangular { min: 0.075, mode: 0.09, max: 0.115 }),
        ],
        equations,
        outputs: vec![
            output("van", t!("VAN"), Some(0.0), Goal::Higher),
            output("tir", t!("TIR"), Some(0.09), Goal::Higher),
            output("tirm", t!("TIR modificada"), Some(0.09), Goal::Higher),
            output("payback", t!("Payback (años)"), Some(6.0), Goal::Lower),
            output("beneficio_neto", t!("Beneficio neto acumulado"), Some(0.0), Goal::Higher),
            output("flujo_caja_total", t!("Flujo de caja acumulado"), Some(0.0), Goal::Higher),
        ],
        correlations: Some(Correlations {
            names: vec!["precio_venta".into(), "volumen".into(), "coste_variable_unitario".into()],
            matrix: vec![vec![1.0, -0.3, 0.45], vec![-0.3, 1.0, 0.0], vec![0.45, 0.0, 1.0]],
        }),
        iterations: 10_000,
        sampling: SamplingMethod::LatinHypercube,
    }
}
