import {
  Activity, AreaChart, BarChart3, Boxes, Calculator, ChartNoAxesCombined, ChartScatter, CircleDot, Dices, FlaskConical, GitCompare, GitFork, Grid3x3, Layers, LineChart, ListChecks, Network, PieChart, Scale,
  Target, Shuffle, Sigma, Spline, Split, SplitSquareHorizontal, SquareFunction, Table2, TrendingUp, Waves, type LucideIcon,
} from "lucide-react";
import { localized, t } from "./i18n.ts";
import { firstOf, DISTRIBUTIONS } from "./distributions.ts";
import { quoted } from "./format";
import type { DatasetInfo, Json } from "./types";

export type ModuleId = "inicio" | "datos" | "estadistica" | "experimentos" | "modelos" | "negocio" | "riesgo" | "solver" | "informes";

export let MODULES: { id: ModuleId; label: string }[];
localized(() => {
  MODULES = [
    { id: "inicio", label: t("Inicio") },
    { id: "datos", label: t("Datos") },
    { id: "estadistica", label: t("Estadística") },
    { id: "experimentos", label: t("Experimentos") },
    { id: "modelos", label: t("Modelos") },
    { id: "negocio", label: t("Negocio") },
    { id: "riesgo", label: t("Riesgo") },
    { id: "solver", label: "Solver" },
    { id: "informes", label: t("Informes") },
  ];
});

const EXPERIMENTS = ["models.balance", "models.anova", "models.transformations", "models.anova_halves"];
export const moduleOf = (kind: string): ModuleId =>
  EXPERIMENTS.includes(kind) ? "experimentos" : ({ stats: "estadistica", models: "modelos", business: "negocio", risk: "riesgo", optim: "solver" })[kind.split(".")[0]] as ModuleId;

export type Accept = "number" | "text" | "date" | "any";
export interface Field {
  key: string;
  label: string;
  type: "column" | "columns" | "number" | "select" | "toggle" | "formula" | "numbers" | "values" | "texts" | "levels" | "order" | "choices" | "effects" | "distribution" | "results";
  accept?: Accept;
  options?: [string, string][];
  optional?: boolean;
  /** The options stand for numbers. */
  numeric?: boolean;
  integer?: boolean;
  min?: number;
  max?: number;
  step?: number;
  slider?: boolean;
  help?: string;
  placeholder?: string;
  /** Shown as a switch in the ribbon as well. */
  ribbon?: boolean;
  when?: (p: Json) => boolean;
}
export interface Method {
  kind: string;
  fields: Field[];
  defaults: (d: DatasetInfo | null) => Json;
}

const isNumeric = (k: string) => k === "number" || k === "integer";
export function columnsOf(d: DatasetInfo | null | undefined, accept: Accept): string[] {
  return (d?.columns ?? [])
    .filter((c) => accept === "any" || (accept === "number" ? isNumeric(c.kind) : accept === "date" ? c.kind === "date" || isNumeric(c.kind) : !isNumeric(c.kind) && c.kind !== "date"))
    .map((c) => c.name);
}
/** Measures first: integers are often identifiers or flags. */
const measures = (d: DatasetInfo | null) => {
  const real = (d?.columns ?? []).filter((c) => c.kind === "number").map((c) => c.name);
  return real.length ? real : columnsOf(d, "number");
};
const dateOf = (d: DatasetInfo | null) => d?.columns.find((c) => c.kind === "date")?.name ?? null;

const alpha = (): Field => ({ key: "alpha", label: t("Significación (α)"), type: "number", min: 0.001, max: 0.5, step: 0.01 });
const group = (): Field => ({ key: "group", label: t("Agrupar por"), type: "column", accept: "any", optional: true });
const time = (): Field => ({ key: "time", label: t("Fecha u orden"), type: "column", accept: "date", optional: true, help: t("Vacío: se usa el orden de las filas.") });

const bins = (): Field => ({ key: "bins", label: t("Intervalos del histograma"), type: "number", integer: true, min: 2, max: 200, optional: true, placeholder: t("Automático") });
const confidence = (): Field => ({ key: "confidence", label: t("Nivel de confianza"), type: "select", numeric: true, options: [["0.9", "90 %"], ["0.95", "95 %"], ["0.99", "99 %"]] });

const STATISTICS = (): [string, string][] => [
  ["count", t("Observaciones")], ["min", t("Mínimo")], ["max", t("Máximo")], ["range", t("Rango")], ["q1", t("Cuartil inferior")], ["q3", t("Cuartil superior")], ["iqr", t("Rango intercuartílico")], ["mean", t("Media")], ["median", t("Mediana")], ["geometric_mean", t("Media geométrica")],
  ["variance", t("Varianza")], ["std", t("Desviación típica")], ["cv", t("Coeficiente de variación (%)")], ["std_error", t("Error estándar de la media")], ["skewness", t("Asimetría")], ["kurtosis", t("Curtosis")], ["std_skewness", t("Asimetría estandarizada")], ["std_kurtosis", t("Curtosis estandarizada")],
];

/** Fields that the factorial analyses share. */
const factorial = (): Field[] => [
  { key: "response", label: t("Respuesta"), type: "column", accept: "number" },
  { key: "factors", label: t("Factores"), type: "columns", accept: "any" },
  { key: "order", label: t("Efectos"), type: "select", numeric: true, options: [["1", t("Solo efectos simples")], ["2", t("Simples e interacciones dobles")], ["3", t("Hasta interacciones triples")]] },
  { key: "excluded", label: t("Efectos del modelo"), type: "effects", help: t("Al quitar un efecto salen las interacciones que lo contienen.") },
];
const transforms = (): Field[] => [
  { key: "transform", label: t("Transformación de la respuesta"), type: "select", options: [["none", t("Sin transformar")], ["sqrt", t("Raíz cuadrada")], ["root4", t("Raíz cuarta")], ["log", t("Logaritmo")], ["box_cox", "Box-Cox"]] },
  { key: "lambda", label: t("λ de Box-Cox"), type: "number", optional: true, placeholder: t("Estimar"), when: (p) => p.transform === "box_cox" },
];
const simplify = (): Field => ({ key: "simplify", label: t("Simplificar el modelo"), type: "toggle", ribbon: true, help: t("Quita paso a paso los efectos no significativos.") });
const identifier = (): Field => ({ key: "id", label: t("Identificador de las filas"), type: "column", accept: "any", optional: true, help: t("Nombra las anomalías; por ejemplo, el orden de ejecución.") });
const ORDER = /^(orden|order|corrida|run|id|n[ºo°]?)(\b|_|$)/i;
/** Response, factors and identifier that the names and the types suggest. */
function experiment(d: DatasetInfo | null) {
  const names = (d?.columns ?? []).map((c) => c.name);
  const orders = names.filter((n) => ORDER.test(n));
  const response = measures(d).filter((n) => !orders.includes(n)).at(-1) ?? "";
  // In the tables of a design the factors come before the orders.
  const before = names.indexOf(orders[0] ?? "");
  const factors = names.slice(0, before > 0 ? before : undefined).filter((n) => n !== response && !orders.includes(n) && d!.columns.find((c) => c.name === n)!.kind !== "date").slice(0, 6);
  return { response, factors, id: orders.find((o) => columnsOf(d, "number").includes(o)) ?? null, orders };
}
const anovaStart = (d: DatasetInfo | null): Json => {
  const { response, factors, id } = experiment(d);
  return { response, factors, order: 2, excluded: [], simplify: false, transform: "none", lambda: null, confidence: 0.95, comparison: "lsd", goal: "max", swapped: [], id };
};

const twoSample = (p: Json) => ["auto", "t_student", "t_welch", "mann_whitney"].includes(p.test);

export let METHODS: Record<string, Method>;
localized(() => {
  METHODS = {
    "stats.describe": {
      kind: "stats.describe",
      fields: [{ key: "columns", label: t("Variables"), type: "columns", accept: "number" }, group(), { key: "statistics", label: t("Estadísticos"), type: "choices", options: STATISTICS() }, bins()],
      defaults: (d) => ({ columns: measures(d).slice(0, 8), group: null, statistics: ["min", "max", "range", "iqr", "mean", "median", "variance", "std", "std_skewness", "std_kurtosis"], bins: null }),
    },
    "stats.normality": {
      kind: "stats.normality",
      fields: [{ key: "column", label: t("Variable"), type: "column", accept: "number" }, group(), alpha(), bins()],
      defaults: (d) => ({ column: measures(d)[0] ?? "", group: null, alpha: 0.05, bins: null }),
    },
    "stats.fit_distribution": {
      kind: "stats.fit_distribution",
      fields: [{ key: "column", label: t("Variable"), type: "column", accept: "number" }, { key: "families", label: t("Distribuciones candidatas"), type: "choices", options: DISTRIBUTIONS.map((x) => [x.id, x.label]), help: t("Sin ninguna marcada se prueban todas.") }, bins()],
      defaults: (d) => ({ column: measures(d)[0] ?? "", families: [], bins: null }),
    },
    "stats.intervals": {
      kind: "stats.intervals",
      fields: [{ key: "column", label: t("Variable"), type: "column", accept: "number" }, group(), confidence()],
      defaults: (d) => ({ column: measures(d)[0] ?? "", group: null, confidence: 0.95 }),
    },
    "stats.distribution": {
      kind: "stats.distribution",
      fields: [
        { key: "distribution", label: t("Distribución"), type: "distribution" },
        { key: "values", label: t("Valores de x"), type: "values", placeholder: "1; 1,96; 2,5", help: t("Se calculan la densidad y la probabilidad acumulada.") },
        { key: "probabilities", label: t("Probabilidades acumuladas"), type: "values", min: 0, max: 1, placeholder: "0,05; 0,5; 0,95", help: t("Entre 0 y 1. Se busca el valor que las deja por debajo.") },
      ],
      defaults: () => ({ distribution: firstOf("normal"), values: [1.96], probabilities: [0.025, 0.5, 0.975] }),
    },
    "stats.hypothesis_test": {
      kind: "stats.hypothesis_test",
      fields: [
        {
          key: "test",
          label: t("Contraste"),
          type: "select",
          options: [
            ["auto", t("Automático según supuestos")],
            ["t_student", t("t de Student")],
            ["t_welch", t("t de Welch")],
            ["t_paired", t("t pareada")],
            ["anova", "ANOVA + Tukey HSD"],
            ["anova_welch", t("ANOVA de Welch")],
            ["mann_whitney", "Mann-Whitney"],
            ["wilcoxon", t("Wilcoxon (pareado)")],
            ["kruskal_wallis", "Kruskal-Wallis + Dunn"],
            ["chi_square", t("Chi-cuadrado")],
            ["fisher_exact", t("Exacto de Fisher 2×2")],
          ],
        },
        { key: "value", label: t("Respuesta"), type: "column", accept: "any" },
        { key: "group", label: t("Grupos"), type: "column", accept: "any", optional: true, when: (p) => !["t_paired", "wilcoxon"].includes(p.test) },
        { key: "second", label: t("Segunda medida"), type: "column", accept: "number", optional: true, when: (p) => ["auto", "t_paired", "wilcoxon"].includes(p.test) },
        { key: "levels", label: t("Grupos que se comparan"), type: "levels", when: twoSample, help: t("Solo si el factor tiene más de dos niveles.") },
        { key: "correction", label: t("Corrección de Dunn"), type: "select", options: [["holm", "Holm"], ["bonferroni", "Bonferroni"]], when: (p) => ["auto", "kruskal_wallis"].includes(p.test) },
        alpha(),
      ],
      defaults: (d) => ({ test: "auto", value: measures(d).at(-1) ?? "", group: columnsOf(d, "text")[0] ?? null, second: null, levels: [], alpha: 0.05, correction: "holm" }),
    },
    "stats.correlation": {
      kind: "stats.correlation",
      fields: [
        { key: "method", label: t("Coeficiente"), type: "select", options: [["pearson", "Pearson"], ["spearman", "Spearman"], ["kendall", "Kendall"]] },
        { key: "columns", label: t("Variables"), type: "columns", accept: "number" },
        alpha(),
      ],
      defaults: (d) => ({ columns: measures(d).slice(0, 10), method: "pearson", alpha: 0.05 }),
    },
    "models.balance": {
      kind: "models.balance",
      fields: [
        { key: "orders", label: t("Órdenes de ejecución"), type: "columns", accept: "number" },
        { key: "factors", label: t("Factores"), type: "columns", accept: "any" },
        { key: "limit", label: t("Valor p mínimo"), type: "number", min: 0.01, max: 0.49, help: t("Un orden es válido si todos los factores lo superan.") },
      ],
      defaults: (d) => {
        const { factors, orders } = experiment(d);
        return { orders: orders.filter((o) => columnsOf(d, "number").includes(o)), factors, limit: 0.3 };
      },
    },
    "models.anova": {
      kind: "models.anova",
      fields: [
        ...factorial(),
        simplify(),
        ...transforms(),
        confidence(),
        { key: "comparison", label: t("Intervalos y comparaciones"), type: "select", options: [["lsd", "LSD"], ["tukey", "Tukey HSD"], ["bonferroni", "Bonferroni"], ["scheffe", t("Scheffé")]] },
        { key: "goal", label: t("Condiciones óptimas"), type: "select", options: [["max", t("Maximizar la respuesta")], ["min", t("Minimizar la respuesta")], ["none", t("No buscar")]] },
        identifier(),
      ],
      defaults: anovaStart,
    },
    "models.transformations": {
      kind: "models.transformations",
      fields: [...factorial(), identifier()],
      defaults: anovaStart,
    },
    "models.anova_halves": {
      kind: "models.anova_halves",
      fields: [{ key: "split", label: t("Factor que parte los datos"), type: "column", accept: "any", optional: true, placeholder: t("El primero de dos niveles"), help: t("Debe tener dos niveles.") }, ...factorial(), simplify(), ...transforms()],
      defaults: (d) => ({ ...anovaStart(d), split: null }),
    },
    "models.selection": {
      kind: "models.selection",
      fields: [
        { key: "formula", label: t("Fórmula con todos los candidatos"), type: "formula" },
        { key: "direction", label: t("Procedimiento"), type: "select", options: [["backward", t("Hacia atrás")], ["forward", t("Hacia delante")], ["stepwise", t("Paso a paso")]] },
        { key: "criterion", label: t("Criterio"), type: "select", options: [["p", t("Valor p")], ["aic", "AIC"]] },
        { key: "p_enter", label: t("p para entrar"), type: "number", min: 0.001, max: 0.5, when: (p) => p.criterion === "p" && p.direction !== "backward" },
        { key: "p_remove", label: t("p para salir"), type: "number", min: 0.001, max: 0.5, when: (p) => p.criterion === "p" && p.direction !== "forward" },
      ],
      defaults: (d) => {
        const m = measures(d);
        const y = m[m.length - 1] ?? "";
        const x = m.length > 1 ? m.slice(0, -1) : columnsOf(d, "number").filter((c) => c !== y);
        return { formula: y ? `${quoted(y)} ~ ${x.slice(0, 8).map(quoted).join(" + ") || "1"}` : "", direction: "backward", criterion: "p", p_enter: 0.05, p_remove: 0.1 };
      },
    },
    "models.compare": {
      kind: "models.compare",
      fields: [{ key: "results", label: t("Modelos que se comparan"), type: "results", help: t("ANOVA, regresiones por mínimos cuadrados y selecciones con la misma respuesta.") }],
      defaults: () => ({ results: [] }),
    },
    "models.regression": {
      kind: "models.regression",
      fields: [
        { key: "formula", label: t("Fórmula"), type: "formula" },
        { key: "method", label: t("Método"), type: "select", options: [["ols", "OLS"], ["wls", t("WLS (ponderada)")], ["ridge", "Ridge (L2)"], ["lasso", "Lasso (L1)"], ["elastic_net", "ElasticNet"]] },
        { key: "weights", label: t("Columna de pesos"), type: "column", accept: "number", optional: true, when: (p) => p.method === "wls" },
        { key: "hc3", label: t("Errores robustos HC3"), type: "toggle", ribbon: true, when: (p) => ["ols", "wls"].includes(p.method) },
        { key: "l1_ratio", label: t("Proporción L1"), type: "number", min: 0, max: 1, step: 0.05, slider: true, when: (p) => p.method === "elastic_net" },
        { key: "folds", label: t("Particiones K-Fold"), type: "number", integer: true, min: 2, max: 20, when: (p) => ["ridge", "lasso", "elastic_net"].includes(p.method) },
        alpha(),
      ],
      defaults: (d) => {
        const m = measures(d);
        const y = m[m.length - 1] ?? "";
        const x = [...m.slice(0, -1).slice(0, 3), ...columnsOf(d, "text").slice(0, 1)];
        return { formula: y ? `${quoted(y)} ~ ${x.map(quoted).join(" + ") || "1"}` : "", method: "ols", weights: null, hc3: false, alpha: 0.05, l1_ratio: 0.5, folds: 5 };
      },
    },
    "models.logistic": {
      kind: "models.logistic",
      fields: [
        { key: "formula", label: t("Fórmula"), type: "formula", help: t("La respuesta debe tener dos valores.") },
        { key: "l2", label: t("Penalización L2"), type: "number", min: 0, step: 0.1 },
        alpha(),
      ],
      defaults: (d) => {
        const last = [...(d?.columns ?? [])].reverse();
        const y = (last.find((c) => c.kind === "integer") ?? last.find((c) => c.kind === "text"))?.name ?? "";
        const x = measures(d).filter((c) => c !== y).slice(0, 3);
        return { formula: y ? `${quoted(y)} ~ ${x.map(quoted).join(" + ") || "1"}` : "", l2: 0, threshold: 0.5, alpha: 0.05 };
      },
    },
    "models.pca": {
      kind: "models.pca",
      fields: [
        { key: "columns", label: t("Variables"), type: "columns", accept: "number" },
        { key: "standardize", label: t("Estandarizar"), type: "toggle", ribbon: true },
        { key: "group", label: t("Colorear por"), type: "column", accept: "any", optional: true },
      ],
      defaults: (d) => ({ columns: measures(d), standardize: true, group: columnsOf(d, "text")[0] ?? null }),
    },
    "models.cluster": {
      kind: "models.cluster",
      fields: [
        { key: "method", label: t("Algoritmo"), type: "select", options: [["kmeans", "K-Means++"], ["hierarchical", t("Jerárquico")], ["dbscan", "DBSCAN"]] },
        { key: "columns", label: t("Variables"), type: "columns", accept: "number" },
        { key: "k", label: t("Número de grupos"), type: "number", integer: true, min: 2, max: 20, slider: true, when: (p) => p.method !== "dbscan" },
        { key: "linkage", label: t("Enlace"), type: "select", options: [["ward", "Ward"], ["complete", t("Completo")], ["average", t("Promedio")]], when: (p) => p.method === "hierarchical" },
        { key: "eps", label: t("Radio ε"), type: "number", min: 0, optional: true, placeholder: t("Automático"), when: (p) => p.method === "dbscan" },
        { key: "min_points", label: t("Vecinos mínimos"), type: "number", integer: true, min: 2, when: (p) => p.method === "dbscan" },
        { key: "standardize", label: t("Estandarizar"), type: "toggle", ribbon: true },
      ],
      defaults: (d) => ({ columns: measures(d).slice(0, 6), method: "kmeans", k: 3, linkage: "ward", eps: null, min_points: 5, standardize: true }),
    },
    "models.decompose": {
      kind: "models.decompose",
      fields: [{ key: "value", label: t("Serie"), type: "column", accept: "number" }, time(), { key: "periods", label: t("Periodos estacionales"), type: "numbers", placeholder: t("Detectar (p. ej. 7; 365)") }],
      defaults: (d) => ({ value: measures(d)[0] ?? "", time: dateOf(d), periods: [] }),
    },
    "models.forecast": {
      kind: "models.forecast",
      fields: [
        { key: "value", label: t("Serie"), type: "column", accept: "number" },
        time(),
        { key: "method", label: t("Método"), type: "select", options: [["auto", t("Mejor en validación")], ["arima", "ARIMA / SARIMA"], ["ets", t("Suavizado exponencial (ETS)")], ["mstl_ets", "MSTL + ETS"]] },
        { key: "horizon", label: t("Periodos futuros"), type: "number", integer: true, min: 1, max: 1000 },
        { key: "holdout", label: t("Reservar para validar"), type: "number", integer: true, min: 0, max: 365, slider: true, optional: true, placeholder: t("Automático") },
        { key: "periods", label: t("Periodos estacionales"), type: "numbers", placeholder: t("Detectar") },
        { key: "order", label: t("Órdenes ARIMA"), type: "order", when: (p) => p.method === "arima" },
        { key: "exog", label: t("Variables explicativas (ARIMAX)"), type: "columns", accept: "number", when: (p) => p.method === "arima" },
      ],
      defaults: (d) => ({ value: measures(d)[0] ?? "", time: dateOf(d), method: "auto", horizon: 30, holdout: null, periods: [], order: null, exog: [], future_exog: [] }),
    },
    "models.garch": {
      kind: "models.garch",
      fields: [
        { key: "value", label: t("Rentabilidades o precios"), type: "column", accept: "number" },
        time(),
        { key: "transform", label: t("La columna contiene"), type: "select", options: [["none", t("Rentabilidades")], ["log", t("Precios (rentab. logarítmica)")], ["simple", t("Precios (rentab. simple)")]] },
        { key: "horizon", label: t("Horizonte"), type: "number", integer: true, min: 1, max: 500 },
        { key: "periods_per_year", label: t("Periodos por año"), type: "number", min: 1 },
      ],
      defaults: (d) => ({ value: measures(d)[0] ?? "", time: dateOf(d), transform: "none", horizon: 20, periods_per_year: 252 }),
    },
    "optim.portfolio": {
      kind: "optim.portfolio",
      fields: [
        { key: "assets", label: t("Activos (rentabilidades)"), type: "columns", accept: "number" },
        { key: "goal", label: t("Objetivo"), type: "select", options: [["max_sharpe", t("Máxima ratio de Sharpe")], ["min_variance", t("Mínima varianza")], ["target_return", t("Rentabilidad objetivo")], ["risk_aversion", t("Aversión al riesgo")]] },
        { key: "target_return", label: t("Rentabilidad anual exigida"), type: "number", step: 0.01, when: (p) => p.goal === "target_return", help: t("0,08 equivale al 8 %.") },
        { key: "risk_aversion", label: t("Aversión al riesgo"), type: "number", min: 0, when: (p) => p.goal === "risk_aversion" },
        { key: "risk_free", label: t("Rentabilidad sin riesgo"), type: "number", step: 0.005 },
        { key: "min_weight", label: t("Peso mínimo"), type: "number", min: -1, max: 1, step: 0.05 },
        { key: "max_weight", label: t("Peso máximo"), type: "number", min: 0, max: 1, step: 0.05 },
        { key: "periods_per_year", label: t("Periodos por año"), type: "number", min: 1 },
        { key: "constraints", label: t("Restricciones de pesos"), type: "texts", placeholder: t("Oro + Emergentes <= 0.3") },
      ],
      defaults: (d) => ({ assets: measures(d), goal: "max_sharpe", periods_per_year: 252, risk_free: 0.02, min_weight: 0, max_weight: 1, target_return: 0.06, risk_aversion: 3, constraints: [] }),
    },
  };
});

export interface RibbonItem {
  label: string;
  icon: LucideIcon;
  kind: string;
  preset?: Json;
  /** Opens a dialog instead of an analysis. */
  dialog?: "design";
}
export interface Family {
  label: string;
  items: RibbonItem[];
}
export let FAMILIES: Partial<Record<ModuleId, Family[]>>;
localized(() => {
  FAMILIES = {
    estadistica: [
      {
        label: t("Exploración"),
        items: [
          { label: t("Descriptivos"), icon: Table2, kind: "stats.describe" },
          { label: t("Normalidad"), icon: Activity, kind: "stats.normality" },
          { label: t("Distribución"), icon: AreaChart, kind: "stats.fit_distribution" },
        ],
      },
      {
        label: t("Inferencia"),
        items: [
          { label: t("Intervalos"), icon: Spline, kind: "stats.intervals" },
          { label: t("Calculadora"), icon: Calculator, kind: "stats.distribution" },
        ],
      },
      {
        label: t("Comparación de grupos"),
        items: [
          { label: t("Automático"), icon: Scale, kind: "stats.hypothesis_test", preset: { test: "auto" } },
          { label: t("Medias"), icon: Sigma, kind: "stats.hypothesis_test", preset: { test: "t_welch" } },
          { label: "ANOVA", icon: BarChart3, kind: "stats.hypothesis_test", preset: { test: "anova" } },
          { label: t("No paramétrico"), icon: Shuffle, kind: "stats.hypothesis_test", preset: { test: "kruskal_wallis" } },
        ],
      },
      {
        label: t("Asociación"),
        items: [
          { label: t("Contingencia"), icon: Split, kind: "stats.hypothesis_test", preset: { test: "chi_square" } },
          { label: t("Correlación"), icon: Grid3x3, kind: "stats.correlation" },
        ],
      },
    ],
    experimentos: [
      {
        label: t("Diseño"),
        items: [
          { label: t("Crear diseño"), icon: Dices, kind: "models.balance", dialog: "design" },
          { label: t("Equilibrio"), icon: ListChecks, kind: "models.balance" },
        ],
      },
      {
        label: t("Análisis"),
        items: [
          { label: t("ANOVA multifactorial"), icon: FlaskConical, kind: "models.anova" },
          { label: t("Transformaciones"), icon: SquareFunction, kind: "models.transformations" },
          { label: t("Mitad de datos"), icon: SplitSquareHorizontal, kind: "models.anova_halves" },
        ],
      },
    ],
    modelos: [
      {
        label: t("Regresión"),
        items: [
          { label: t("Lineal"), icon: TrendingUp, kind: "models.regression", preset: { method: "ols" } },
          { label: t("Regularizada"), icon: ChartNoAxesCombined, kind: "models.regression", preset: { method: "elastic_net" } },
          { label: t("Logística"), icon: GitFork, kind: "models.logistic" },
          { label: t("Selección"), icon: ListChecks, kind: "models.selection" },
          { label: t("Comparar"), icon: GitCompare, kind: "models.compare" },
        ],
      },
      {
        label: t("Multivariante"),
        items: [
          { label: "PCA", icon: ChartScatter, kind: "models.pca" },
          { label: "K-Means", icon: CircleDot, kind: "models.cluster", preset: { method: "kmeans" } },
          { label: t("Jerárquico"), icon: Network, kind: "models.cluster", preset: { method: "hierarchical" } },
          { label: "DBSCAN", icon: Boxes, kind: "models.cluster", preset: { method: "dbscan" } },
        ],
      },
      {
        label: t("Series temporales"),
        items: [
          { label: t("Descomponer"), icon: Layers, kind: "models.decompose" },
          { label: t("Pronóstico"), icon: LineChart, kind: "models.forecast" },
          { label: t("Volatilidad"), icon: Waves, kind: "models.garch" },
        ],
      },
    ],
    negocio: [
      {
        label: t("Explorar"),
        items: [
          { label: t("Tabla dinámica"), icon: Table2, kind: "business.pivot" },
          { label: t("Gráfico"), icon: BarChart3, kind: "business.chart" },
        ],
      },
      {
        label: t("Qué pasaría si"),
        items: [
          { label: t("Buscar objetivo"), icon: Target, kind: "business.goal_seek" },
          { label: t("Sensibilidad"), icon: Grid3x3, kind: "business.sensitivity" },
        ],
      },
    ],
    solver: [
      {
        label: t("Problema"),
        items: [
          { label: t("Lineal y entero"), icon: ChartNoAxesCombined, kind: "optim.linear" },
          { label: t("Escenarios"), icon: Layers, kind: "optim.scenarios" },
          { label: t("Cartera"), icon: PieChart, kind: "optim.portfolio" },
        ],
      },
    ],
  };
});

export let KIND_LABEL: Record<string, string>;
localized(() => {
  KIND_LABEL = {
    "stats.describe": t("Descriptivos"),
    "stats.normality": t("Normalidad"),
    "stats.fit_distribution": t("Ajuste de distribución"),
    "stats.hypothesis_test": t("Contraste de hipótesis"),
    "stats.correlation": t("Correlación"),
    "stats.intervals": t("Intervalos de confianza"),
    "stats.distribution": t("Calculadora de distribuciones"),
    "models.balance": t("Equilibrio de los órdenes"),
    "models.anova": t("ANOVA multifactorial"),
    "models.transformations": t("Transformaciones de la respuesta"),
    "models.anova_halves": t("ANOVA con la mitad de los datos"),
    "models.selection": t("Selección de variables"),
    "models.compare": t("Comparador de modelos"),
    "models.regression": t("Regresión lineal"),
    "models.logistic": t("Regresión logística"),
    "models.pca": t("Componentes principales"),
    "models.cluster": t("Clustering"),
    "models.decompose": t("Descomposición"),
    "models.forecast": t("Pronóstico"),
    "business.pivot": t("Tabla dinámica"),
    "business.chart": t("Gráfico"),
    "business.goal_seek": t("Buscar objetivo"),
    "business.sensitivity": t("Tabla de sensibilidad"),
    "models.garch": t("Volatilidad GARCH"),
    "risk.monte_carlo": t("Simulación de Monte Carlo"),
    "optim.linear": t("Modelo lineal y entero"),
    "optim.scenarios": t("Escenarios"),
    "optim.portfolio": t("Cartera de Markowitz"),
  };
});
/** Results that hold a model the comparison understands. */
export const COMPARABLE = ["models.anova", "models.regression", "models.selection"];
export const NEEDS_DATA = (kind: string) => ["stats", "models", "business"].includes(kind.split(".")[0]) && !["stats.distribution", "models.compare", "business.goal_seek", "business.sensitivity"].includes(kind);
