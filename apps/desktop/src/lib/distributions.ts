import { localized, t } from "./i18n.ts";

export type DistributionValue = { family: string } & Record<string, number | string>;
interface DistributionInfo {
  id: string;
  label: string;
  /** Parameters with their name and their first value. */
  params: [string, string, number][];
}

/** Continuous families of the engine, the usual ones first. */
export let DISTRIBUTIONS: DistributionInfo[];
localized(() => {
  const shape = (v: number): [string, string, number] => ["shape", t("Forma"), v];
  const scale = (v = 1): [string, string, number] => ["scale", t("Escala"), v];
  const location: [string, string, number] = ["location", t("Posición"), 0];
  DISTRIBUTIONS = [
    { id: "normal", label: t("Normal"), params: [["mean", t("Media"), 0], ["std", t("Desviación típica"), 1]] },
    { id: "student_t", label: t("t de Student"), params: [["df", t("Grados de libertad"), 10], location, scale()] },
    { id: "chi_square", label: t("Chi-cuadrado"), params: [["df", t("Grados de libertad"), 10]] },
    { id: "f", label: t("F de Fisher"), params: [["df1", t("gl del numerador"), 3], ["df2", t("gl del denominador"), 20]] },
    { id: "lognormal", label: "Lognormal", params: [["mu", t("μ (media del log)"), 0], ["sigma", t("σ (desv. del log)"), 0.5]] },
    { id: "gamma", label: "Gamma", params: [shape(2), scale()] },
    { id: "beta", label: "Beta", params: [["alpha", "α", 2], ["beta", "β", 5], ["min", t("Mínimo"), 0], ["max", t("Máximo"), 1]] },
    { id: "weibull", label: "Weibull", params: [shape(1.5), scale()] },
    { id: "exponential", label: t("Exponencial"), params: [["rate", t("Tasa"), 1]] },
    { id: "uniform", label: t("Uniforme"), params: [["min", t("Mínimo"), 0], ["max", t("Máximo"), 1]] },
    { id: "triangular", label: "Triangular", params: [["min", t("Mínimo"), 0], ["mode", t("Más probable"), 0.5], ["max", t("Máximo"), 1]] },
    { id: "logistic", label: t("Logística"), params: [location, scale()] },
    { id: "loglogistic", label: t("Loglogística"), params: [shape(3), scale()] },
    { id: "gumbel_max", label: t("Gumbel (máximo)"), params: [location, scale()] },
    { id: "gumbel_min", label: t("Gumbel (mínimo)"), params: [location, scale()] },
    { id: "laplace", label: "Laplace", params: [location, scale()] },
    { id: "rayleigh", label: "Rayleigh", params: [scale()] },
    { id: "pareto", label: "Pareto", params: [shape(3), ["min", t("Mínimo"), 1]] },
    { id: "inverse_gaussian", label: t("Gaussiana inversa"), params: [["mean", t("Media"), 1], shape(3)] },
    { id: "birnbaum_saunders", label: "Birnbaum-Saunders", params: [shape(0.5), scale()] },
    { id: "half_normal", label: t("Seminormal"), params: [scale()] },
  ];
});

export function firstOf(family: string): DistributionValue {
  const d = DISTRIBUTIONS.find((x) => x.id === family)!;
  return Object.fromEntries([["family", family], ...d.params.map(([k, , v]) => [k, v])]) as DistributionValue;
}
