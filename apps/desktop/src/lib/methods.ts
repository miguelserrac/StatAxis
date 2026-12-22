import {
  Activity, AreaChart, BarChart3, Boxes, ChartNoAxesCombined, ChartScatter, CircleDot, GitFork, Grid3x3, Layers, LineChart, Network, PieChart, Scale,
  Shuffle, Sigma, Split, Table2, TrendingUp, Waves, type LucideIcon,
} from "lucide-react";
import { localized, t } from "./i18n.ts";
import { quoted } from "./format";
import type { DatasetInfo, Json } from "./types";

export type ModuleId = "inicio" | "datos" | "estadistica" | "modelos" | "riesgo" | "solver" | "informes";

export let MODULES: { id: ModuleId; label: string }[];
localized(() => {
  MODULES = [
    { id: "inicio", label: t("Inicio") },
    { id: "datos", label: t("Datos") },
    { id: "estadistica", label: t("Estadística") },
    { id: "modelos", label: t("Modelos") },
    { id: "riesgo", label: t("Riesgo") },
    { id: "solver", label: "Solver" },
    { id: "informes", label: t("Informes") },
  ];
});

export const moduleOf = (kind: string): ModuleId =>
  ({ stats: "estadistica", models: "modelos", risk: "riesgo", optim: "solver" })[kind.split(".")[0]] as ModuleId;

export type Accept = "number" | "text" | "date" | "any";
export interface Field {
  key: string;
  label: string;
  type: "column" | "columns" | "number" | "select" | "toggle" | "formula" | "numbers" | "texts" | "levels" | "order";
  accept?: Accept;
  options?: [string, string][];
  optional?: boolean;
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

const twoSample = (p: Json) => ["auto", "t_student", "t_welch", "mann_whitney"].includes(p.test);

export let METHODS: Record<string, Method>;
localized(() => {
  METHODS = {
    "stats.describe": {
      kind: "stats.describe",
      fields: [{ key: "columns", label: t("Variables"), type: "columns", accept: "number" }, group()],
      defaults: (d) => ({ columns: measures(d).slice(0, 8), group: null }),
    },
    "stats.normality": {
      kind: "stats.normality",
      fields: [{ key: "column", label: t("Variable"), type: "column", accept: "number" }, group(), alpha()],
      defaults: (d) => ({ column: measures(d)[0] ?? "", group: null, alpha: 0.05 }),
    },
    "stats.fit_distribution": {
      kind: "stats.fit_distribution",
      fields: [{ key: "column", label: t("Variable"), type: "column", accept: "number" }],
      defaults: (d) => ({ column: measures(d)[0] ?? "", families: [] }),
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
      ],
      defaults: (d) => ({ columns: measures(d).slice(0, 10), method: "pearson" }),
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
    modelos: [
      {
        label: t("Regresión"),
        items: [
          { label: t("Lineal"), icon: TrendingUp, kind: "models.regression", preset: { method: "ols" } },
          { label: t("Regularizada"), icon: ChartNoAxesCombined, kind: "models.regression", preset: { method: "elastic_net" } },
          { label: t("Logística"), icon: GitFork, kind: "models.logistic" },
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
    "models.regression": t("Regresión lineal"),
    "models.logistic": t("Regresión logística"),
    "models.pca": t("Componentes principales"),
    "models.cluster": t("Clustering"),
    "models.decompose": t("Descomposición"),
    "models.forecast": t("Pronóstico"),
    "models.garch": t("Volatilidad GARCH"),
    "risk.monte_carlo": t("Simulación de Monte Carlo"),
    "optim.linear": t("Modelo lineal y entero"),
    "optim.scenarios": t("Escenarios"),
    "optim.portfolio": t("Cartera de Markowitz"),
  };
});
export const NEEDS_DATA = (kind: string) => kind.startsWith("stats.") || kind.startsWith("models.");
