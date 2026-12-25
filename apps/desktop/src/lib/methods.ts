import {
  Activity, AreaChart, BarChart3, Boxes, Calculator, ClipboardCheck, ChartNoAxesCombined, ChartNoAxesColumnDecreasing, ChartScatter, CircleDot, Combine, Dices, FlaskConical, Gauge, GitCompare, GitFork, Grid3x3, HeartPulse, Hourglass, Layers, LineChart, Link2, ListChecks, ListOrdered, Mountain, Network, PackageCheck, PieChart, Radio, Repeat, Ruler, Scale, ScanSearch,
  Target, Wand2, Shuffle, Sigma, Spline, Split, SplitSquareHorizontal, SquareFunction, Table2, TrendingUp, Triangle, Users, Waves, type LucideIcon,
} from "lucide-react";
import { localized, t } from "./i18n.ts";
import { firstOf, DISTRIBUTIONS } from "./distributions.ts";
import { quoted } from "./format";
import type { DatasetInfo, Json } from "./types";

export type ModuleId = "inicio" | "datos" | "estadistica" | "experimentos" | "calidad" | "modelos" | "negocio" | "riesgo" | "solver" | "informes";

export let MODULES: { id: ModuleId; label: string }[];
localized(() => {
  MODULES = [
    { id: "inicio", label: t("Inicio") },
    { id: "datos", label: t("Datos") },
    { id: "estadistica", label: t("Estadística") },
    { id: "experimentos", label: t("Experimentos") },
    { id: "calidad", label: t("Calidad") },
    { id: "modelos", label: t("Modelos") },
    { id: "negocio", label: t("Negocio") },
    { id: "riesgo", label: t("Riesgo") },
    { id: "solver", label: "Solver" },
    { id: "informes", label: t("Informes") },
  ];
});

const EXPERIMENTS = ["models.balance", "models.general", "models.anova", "models.transformations", "models.anova_halves", "models.surface", "models.screening", "models.mixture", "models.taguchi", "models.desirability"];
export const moduleOf = (kind: string): ModuleId =>
  EXPERIMENTS.includes(kind) ? "experimentos" : ({ stats: "estadistica", quality: "calidad", models: "modelos", business: "negocio", risk: "riesgo", optim: "solver" })[kind.split(".")[0]] as ModuleId;

export type Accept = "number" | "text" | "date" | "any";
export interface Field {
  key: string;
  label: string;
  type: "column" | "columns" | "number" | "select" | "toggle" | "formula" | "numbers" | "values" | "text" | "texts" | "levels" | "level" | "order" | "choices" | "effects" | "distribution" | "results" | "goals" | "references" | "products" | "changes" | "profiles" | "ranking";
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
  /** Parameter with the column, or columns, whose values are offered. */
  of?: string;
  /** Parameter with the columns among which to choose. */
  from?: string;
  /** Value chosen at first among those offered. */
  prefer?: RegExp;
  /** Name of each profile until another is written. */
  naming?: (n: number) => string;
}
export interface Method {
  kind: string;
  fields: Field[];
  defaults: (d: DatasetInfo | null) => Json;
  /** Changes that a new test asks of the parameters. */
  adapt?: (p: Json, d: DatasetInfo | null) => Json;
}

const isNumeric = (k: string) => k === "number" || k === "integer";
export function columnsOf(d: DatasetInfo | null | undefined, accept: Accept): string[] {
  return (d?.columns ?? [])
    .filter((c) => accept === "any" || (accept === "number" ? isNumeric(c.kind) : accept === "date" ? c.kind === "date" || isNumeric(c.kind) : !isNumeric(c.kind) && c.kind !== "date"))
    .map((c) => c.name);
}
/** Names of the columns that a result writes in its table, in both languages. */
const SAVED = /^(RESIDUOS|RESIDUALS|PREDICHOS|PREDICTED|RESIDUOS_EST|STD_RESIDUALS|LEVERAGE|COOK|PROBABILIDAD|PROBABILITY|PREDICTOR_LINEAL|LINEAR_PREDICTOR|RIESGO_RELATIVO|RELATIVE_RISK|MARTINGALA|MARTINGALE|RES_DESVIACION|DEVIANCE_RES|INFLUENCIA|INFLUENCE|VIDA_MEDIANA|MEDIAN_LIFE|COX_SNELL|PUNTUACION|SCORE)(_\d+)?$/;
/** The table without the columns saved from results: they are never the starting point of another analysis. */
export function original<D extends DatasetInfo | null>(d: D): D {
  const columns = d?.columns.filter((c) => !SAVED.test(c.name)) ?? [];
  return d && columns.length && columns.length < d.columns.length ? { ...d, columns } : d;
}
/** Measures first: integers are often identifiers or flags. */
const measures = (d: DatasetInfo | null) => {
  const real = (d?.columns ?? []).filter((c) => c.kind === "number").map((c) => c.name);
  return real.length ? real : columnsOf(d, "number");
};
/** Every number except the identifiers. */
const quantities = (d: DatasetInfo | null) => columnsOf(d, "number").filter((n) => !ORDER.test(n));
const dateOf = (d: DatasetInfo | null) => d?.columns.find((c) => c.kind === "date")?.name ?? null;

const alpha = (): Field => ({ key: "alpha", label: t("Significación (α)"), type: "number", min: 0.001, max: 0.5, step: 0.01 });
const group = (): Field => ({ key: "group", label: t("Agrupar por"), type: "column", accept: "any", optional: true });
const changeOf = (): Field => ({ key: "change", label: t("Usar las series"), type: "select", options: [["none", t("Tal como están")], ["diff", t("En diferencias")], ["log_diff", t("En crecimiento relativo")]], help: t("Las series con tendencia necesitan diferencias.") });
const lagsOf = (): Field => ({ key: "lags", label: t("Retardos"), type: "number", integer: true, min: 1, max: 24, optional: true, placeholder: t("Los de menor AIC") });
/** Consumption explained by the rest when the names say so; otherwise the last measure. */
const econ = (d: DatasetInfo | null) => {
  const all = quantities(d);
  const y = all.find((n) => /^(consumo|consumption|ventas|sales|y$)/i.test(n)) ?? all.at(-1);
  return y ? [y, ...all.filter((n) => n !== y)] : [];
};
const seriesOf = (d: DatasetInfo | null, most: number) => quantities(d).slice(0, most);
/** Columns with the same start and another ending, such as `dolor_inicio` and `dolor_mes3`. */
function series(d: DatasetInfo | null, accept: Accept): string[][] {
  const sets = new Map<string, string[]>();
  for (const c of columnsOf(d, accept)) {
    const stem = /^(.*?)([_ .-][^_ .-]+|\d+)$/.exec(c)?.[1];
    if (stem) sets.set(stem, [...(sets.get(stem) ?? []), c]);
  }
  return [...sets.values()].filter((s) => s.length > 1);
}
const largest = (sets: string[][]) => sets.reduce<string[]>((a, b) => (b.length > a.length ? b : a), []);
/** Measures that suit a test of repeated measures. */
function repeatedColumns(test: string, d: DatasetInfo | null, now: string[] = []): string[] {
  const accept: Accept = test === "friedman" ? "number" : "any";
  const usable = now.filter((c) => columnsOf(d, accept).includes(c));
  if (test === "mcnemar") return usable.length === 2 ? usable : (series(d, "text")[0] ?? usable).slice(0, 2);
  const texts = usable.some((c) => columnsOf(d, "text").includes(c));
  if (usable.length > 2 && (test === "friedman" || texts)) return usable;
  return test === "friedman" ? (series(d, "number").find((s) => s.length > 2) ?? measures(d).slice(0, 3)) : (series(d, "text").find((s) => s.length > 2) ?? usable);
}
const SUBJECT = /^(id|orden|order|corrida|run|n[ºo°]?|paciente|patient|sujeto|subject|caso|case|muestra|sample|c[oó]digo|code|bloque|block|participante|participant)(\b|_|$)/i;
const RATERS = /evaluador|rater|juez|judge|observador|observer|radi[oó]log|m[eé]dico|inspector|cod/i;
const time = (): Field => ({ key: "time", label: t("Fecha u orden"), type: "column", accept: "date", optional: true, help: t("Vacío: se usa el orden de las filas.") });

const colour = (): Field => ({ key: "group", label: t("Colorear por"), type: "column", accept: "any", optional: true });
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
/** Numeric factors and responses of a design. */
const optimise = (d: DatasetInfo | null) => {
  const { response, factors, orders } = experiment(d);
  const numbers = columnsOf(d, "number");
  const numeric = factors.filter((f) => numbers.includes(f));
  const after = numbers.filter((n) => !orders.includes(n) && !numeric.includes(n));
  return { response: after[0] ?? response, factors: numeric.filter((f) => f !== after[0]), responses: after.length ? after : [response] };
};
const goalFields = (): Field[] => [
  { key: "goal", label: t("Objetivo"), type: "select", options: [["max", t("Maximizar la respuesta")], ["min", t("Minimizar la respuesta")], ["target", t("Alcanzar un valor")]] },
  { key: "target", label: t("Valor buscado"), type: "number", optional: true, when: (p) => p.goal === "target" },
];
const surfaceOrder = (): Field => ({ key: "order", label: t("Modelo"), type: "select", options: [["linear", t("Lineal")], ["interactions", t("Con interacciones")], ["quadratic", t("Cuadrático completo")]] });
const anovaStart = (d: DatasetInfo | null): Json => {
  const { response, factors, id } = experiment(d);
  return { response, factors, order: 2, excluded: [], simplify: false, transform: "none", lambda: null, confidence: 0.95, comparison: "lsd", controls: {}, goal: "max", swapped: [], id };
};

const ofMeans = (p: Json) => ["one_mean", "two_means", "anova"].includes(p.test);
const ofCounts = (p: Json) => /_(proportions?|rates?)$/.test(String(p.test));
const alternative = (): Field => ({ key: "alternative", label: t("Hipótesis alternativa"), type: "select", options: [["two_sided", t("Distinto de (≠)")], ["less", t("Menor que (<)")], ["greater", t("Mayor que (>)")]] });
const twoRaters = (p: Json) => p.method === "cohen" || (p.method === "auto" && p.columns?.length === 2);
const YES = /^(s[ií]|yes|y|1|true|verdadero|positiv[oa]?|positive|[eé]xito|success)$/i;
const pairLevels = (when?: (p: Json) => boolean): Field => ({ key: "levels", label: t("Grupos que se comparan"), type: "levels", when, help: t("Solo si el factor tiene más de dos niveles.") });
/** Response against the first measures and, if asked, the first factor. */
const startFormula = (d: DatasetInfo | null, most: number, response?: string) => {
  const m = measures(d);
  const y = response ?? m.at(-1) ?? "";
  const others = m.filter((c) => c !== y && !ORDER.test(c));
  const x = (others.length ? others : quantities(d).filter((c) => c !== y)).slice(0, most);
  return y ? `${quoted(y)} ~ ${x.map(quoted).join(" + ") || "1"}` : "";
};
const startXy = (d: DatasetInfo | null) => {
  const m = measures(d);
  const y = m.at(-1) ?? "";
  return { x: [...m, ...quantities(d)].find((c) => c !== y && !ORDER.test(c)) ?? columnsOf(d, "number").find((c) => c !== y) ?? "", y };
};
const xy = (): Field[] => [
  { key: "x", label: t("Variable explicativa (X)"), type: "column", accept: "number" },
  { key: "y", label: t("Respuesta (Y)"), type: "column", accept: "number" },
];
/** Models that become a straight line, as the engine names them. */
const curves = (): [string, string][] => [
  ["linear", t("Lineal")], ["sqrt_y", t("Raíz de Y")], ["exponential", t("Exponencial")], ["reciprocal_y", t("Inverso de Y")], ["squared_y", t("Cuadrado de Y")], ["sqrt_x", t("Raíz de X")], ["double_sqrt", t("Doble raíz")],
  ["log_y_sqrt_x", t("Log de Y, raíz de X")], ["reciprocal_y_sqrt_x", t("Inverso de Y, raíz de X")], ["squared_y_sqrt_x", t("Cuadrado de Y, raíz de X")], ["log_x", t("Logarítmico de X")], ["sqrt_y_log_x", t("Raíz de Y, log de X")],
  ["multiplicative", t("Potencial")], ["reciprocal_y_log_x", t("Inverso de Y, log de X")], ["squared_y_log_x", t("Cuadrado de Y, log de X")], ["reciprocal_x", t("Inverso de X")], ["sqrt_y_reciprocal_x", t("Raíz de Y, inverso de X")],
  ["s_curve", t("Curva S")], ["double_reciprocal", t("Doble inverso")], ["squared_y_reciprocal_x", t("Cuadrado de Y, inverso de X")], ["squared_x", t("Cuadrado de X")], ["sqrt_y_squared_x", t("Raíz de Y, cuadrado de X")],
  ["log_y_squared_x", t("Log de Y, cuadrado de X")], ["reciprocal_y_squared_x", t("Inverso de Y, cuadrado de X")], ["double_squared", t("Doble cuadrado")], ["logistic", t("Logístico")], ["log_probit", t("Log probit")],
];
/** First column whose name says what it is. */
const named = (d: DatasetInfo | null, pattern: RegExp, accept: Accept = "any") => columnsOf(d, accept).find((c) => pattern.test(c)) ?? null;
const SUBGROUP = /^(muestra|subgrupo|lote|turno|sample|subgroup|batch|shift)/i;
const STATUS = /^(estado|status|event|censur|cens|fallo|failed|fin$|resultado)/i;
const FAILED = /^(1|s[ií]|yes|true|verdadero|fall(o|ó|ado|a)|fail(ed|ure)?|f|muert[oe]|fallecid[oa]|exitus|dead|death|died|event[o]?|recaída|recaida|relapsed?|recurrence)$/i;
const HEAT = /^temp/i;
const STRESS = /^(tensi[oó]n|volt|carga|load|esfuerzo|stress|presi[oó]n|pressure)/i;
const COUNT = /^(defect|fallo|rechaz|reject|fail|nonconf)/i;
const INSPECTED = /^(revisad|inspec|tama|size|checked|n$)/i;
const subgroup = (when?: (p: Json) => boolean): Field => ({ key: "subgroup", label: t("Subgrupo"), type: "column", accept: "any", optional: true, placeholder: t("Filas consecutivas"), when });
const size = (when: (p: Json) => boolean): Field => ({ key: "size", label: t("Medidas por subgrupo"), type: "number", integer: true, min: 1, max: 1000, when });
const isCount = (p: Json) => ["p", "np", "c", "u"].includes(p.chart);
const twoSample = (p: Json) => ["auto", "t_student", "t_welch", "mann_whitney"].includes(p.test);

const lives = (): Field[] => [
  { key: "time", label: t("Duración"), type: "column", accept: "number", help: t("Tiempo o ciclos hasta el fallo o hasta el final del ensayo.") },
  { key: "status", label: t("Estado al terminar"), type: "column", accept: "any", optional: true, placeholder: t("Todas fallaron") },
  { key: "failed", label: t("Valor que indica fallo"), type: "level", of: "status", prefer: FAILED, when: (p) => Boolean(p.status), help: t("Las demás filas son unidades retiradas sin fallo (censuradas).") },
  group(),
];
const lifeStart = (d: DatasetInfo | null): Json => {
  const numbers = columnsOf(d, "number");
  const status = columnsOf(d, "any").find((c) => STATUS.test(c)) ?? null;
  const time = numbers.find((c) => c !== status && /^(tiempo|horas|ciclos|vida|duraci|dias|días|semanas|meses|años|seguimiento|time|hours|cycles|life|days|weeks|months|years|follow|km)/i.test(c)) ?? numbers.find((c) => c !== status) ?? "";
  return { time, status, failed: null, group: columnsOf(d, "text").find((c) => c !== status) ?? null };
};

/** Time, state and covariates that the names of the columns suggest. */
const survivors = (d: DatasetInfo | null) => {
  const { time: first, status } = lifeStart(d);
  const from = named(d, /^(desde|inicio|entrada|from|start|entry|lower)/i, "number");
  const upper = named(d, /^(hasta|fin|salida|to$|end|stop|upper)/i, "number");
  const id = named(d, /^(id|paciente|sujeto|unidad|patient|subject|unit)(\b|_|$)/i);
  const covariates = columnsOf(d, "any").filter((c) => ![...(from && upper ? [from, upper] : [first]), status, id].includes(c) && !ORDER.test(c) && d!.columns.find((x) => x.name === c)!.kind !== "date").slice(0, 8);
  return { time: first, limits: from && upper ? [from, upper] : null, status, covariates, id };
};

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
            ["anova", t("ANOVA con Tukey o Dunnett")],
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
        { key: "control", label: t("Grupo de control"), type: "level", of: "group", optional: true, placeholder: t("Comparar todas las parejas"), when: (p) => Boolean(p.group) && ["auto", "anova", "anova_welch", "kruskal_wallis"].includes(p.test), help: t("Con más de dos grupos, cada uno se compara solo con el de control: Dunnett tras el ANOVA.") },
        alpha(),
      ],
      defaults: (d) => ({ test: "auto", value: measures(d).at(-1) ?? "", group: columnsOf(d, "text")[0] ?? null, second: null, levels: [], alpha: 0.05, correction: "holm", control: null }),
    },
    "stats.repeated": {
      kind: "stats.repeated",
      fields: [
        { key: "test", label: t("Contraste"), type: "select", options: [["friedman", t("Friedman (valores)")], ["mcnemar", t("McNemar (dos medidas de sí o no)")], ["cochran", t("Q de Cochran (varias de sí o no)")]] },
        { key: "long", label: t("Una fila por medida"), type: "toggle", help: t("Actívalo si los sujetos, las condiciones y los resultados están cada uno en una columna.") },
        { key: "columns", label: t("Medidas"), type: "columns", accept: "number", when: (p) => !p.long && p.test === "friedman", help: t("Una columna por medida y una fila por sujeto.") },
        { key: "columns", label: t("Medidas"), type: "columns", accept: "any", when: (p) => !p.long && p.test !== "friedman", help: t("Una columna por medida y una fila por sujeto.") },
        { key: "value", label: t("Resultado"), type: "column", accept: "any", when: (p) => p.long },
        { key: "condition", label: t("Medida o condición"), type: "column", accept: "any", when: (p) => p.long },
        { key: "subject", label: t("Sujeto o bloque"), type: "column", accept: "any", when: (p) => p.long },
        { key: "positive", label: t("Valor que cuenta como éxito"), type: "level", of: "columns", prefer: YES, when: (p) => !p.long && p.test !== "friedman" },
        { key: "positive", label: t("Valor que cuenta como éxito"), type: "level", of: "value", prefer: YES, when: (p) => p.long && p.test !== "friedman" },
        { key: "method", label: t("Valor p de McNemar"), type: "select", options: [["auto", t("Según el número de cambios")], ["exact", t("Exacto")], ["asymptotic", t("Asintótico con corrección")], ["uncorrected", t("Asintótico sin corrección")]], when: (p) => p.test !== "friedman" },
        { key: "correction", label: t("Comparaciones por parejas"), type: "select", options: [["holm", "Holm"], ["bonferroni", "Bonferroni"], ["nemenyi", "Nemenyi"]], when: (p) => p.test === "friedman" },
        { key: "correction", label: t("Comparaciones por parejas"), type: "select", options: [["holm", "Holm"], ["bonferroni", "Bonferroni"]], when: (p) => p.test === "cochran" },
        alpha(),
      ],
      defaults: (d) => {
        const texts = columnsOf(d, "text");
        const subject = columnsOf(d, "any").find((c) => SUBJECT.test(c)) ?? texts[1] ?? null;
        return { test: "friedman", columns: repeatedColumns("friedman", d), long: false, value: measures(d).at(-1) ?? null, condition: texts.find((c) => c !== subject) ?? null, subject, positive: null, method: "auto", correction: "holm", alpha: 0.05 };
      },
      adapt: (p, d) => ({ columns: repeatedColumns(p.test, d, p.columns), correction: p.test !== "friedman" && p.correction === "nemenyi" ? "holm" : p.correction }),
    },
    "stats.agreement": {
      kind: "stats.agreement",
      fields: [
        { key: "columns", label: t("Evaluadores"), type: "columns", accept: "any", help: t("Una columna por evaluador y una fila por caso.") },
        { key: "method", label: t("Kappa"), type: "select", options: [["auto", t("Según el número de evaluadores")], ["cohen", t("Cohen (dos)")], ["fleiss", t("Fleiss (dos o más)")]] },
        { key: "weights", label: t("Pesos de los desacuerdos"), type: "select", options: [["none", t("Sin ponderar")], ["linear", t("Lineales")], ["quadratic", t("Cuadráticos")]], when: twoRaters, help: t("Solo si las categorías tienen un orden.") },
        { key: "order", label: t("Categorías de menor a mayor"), type: "ranking", of: "columns", when: (p) => twoRaters(p) && p.columns.length > 0 },
        confidence(),
      ],
      defaults: (d) => {
        const sets = series(d, "text");
        return { columns: sets.find((s) => s.some((c) => RATERS.test(c))) ?? series(d, "number").find((s) => s.some((c) => RATERS.test(c))) ?? sets.at(-1) ?? columnsOf(d, "text").slice(0, 2), method: "auto", weights: "none", order: [], confidence: 0.95 };
      },
    },
    "stats.reliability": {
      kind: "stats.reliability",
      fields: [
        { key: "columns", label: t("Ítems de la escala"), type: "columns", accept: "number", help: t("Una columna por ítem y una fila por persona.") },
        { key: "reversed", label: t("Ítems que se invierten"), type: "columns", from: "columns", accept: "number", when: (p) => p.columns?.length > 0, help: t("Los redactados en sentido contrario a los demás.") },
        confidence(),
      ],
      defaults: (d) => {
        const items = largest(series(d, "number"));
        return { columns: items.length > 2 ? items : measures(d), reversed: [], confidence: 0.95 };
      },
    },
    "stats.outliers": {
      kind: "stats.outliers",
      fields: [
        { key: "method", label: t("Contraste"), type: "select", options: [["grubbs", t("Grubbs (un anómalo)")], ["esd", t("ESD generalizado (varios)")]] },
        { key: "column", label: t("Variable"), type: "column", accept: "number" },
        { key: "group", label: t("Grupos"), type: "column", accept: "any", optional: true, help: t("Busca por separado en cada grupo.") },
        { key: "side", label: t("Dónde se busca"), type: "select", options: [["both", t("En los dos extremos")], ["high", t("Solo entre los más altos")], ["low", t("Solo entre los más bajos")]], when: (p) => p.method === "grubbs" },
        { key: "max", label: t("Máximo de anómalos"), type: "number", integer: true, min: 1, optional: true, placeholder: t("El 10 % de los datos"), when: (p) => p.method === "esd" },
        alpha(),
        { key: "id", label: t("Identificador de las filas"), type: "column", accept: "any", optional: true, help: t("Nombra las filas señaladas; por ejemplo, un código de muestra.") },
      ],
      defaults: (d) => ({ method: "grubbs", column: measures(d).at(-1) ?? "", group: null, side: "both", max: null, alpha: 0.05, id: columnsOf(d, "any").find((c) => SUBJECT.test(c)) ?? null }),
    },
    "stats.one_sample": {
      kind: "stats.one_sample",
      fields: [
        { key: "column", label: t("Variable"), type: "column", accept: "number" },
        { key: "mean", label: t("Media o mediana propuesta"), type: "number" },
        { key: "std", label: t("Desviación típica propuesta"), type: "number", min: 0, optional: true, placeholder: t("Sin contrastar") },
        alternative(),
        confidence(),
      ],
      defaults: (d) => ({ column: measures(d)[0] ?? "", mean: 0, std: null, alternative: "two_sided", confidence: 0.95 }),
    },
    "stats.two_sample": {
      kind: "stats.two_sample",
      fields: [
        { key: "value", label: t("Variable"), type: "column", accept: "number" },
        { key: "group", label: t("Grupos"), type: "column", accept: "any", optional: true, placeholder: t("Comparar dos columnas") },
        pairLevels((p) => Boolean(p.group)),
        { key: "second", label: t("Segunda columna"), type: "column", accept: "number", optional: true, when: (p) => !p.group },
        { key: "paired", label: t("Datos emparejados"), type: "toggle", when: (p) => !p.group, help: t("Las dos columnas miden los mismos individuos.") },
        { key: "difference", label: t("Diferencia de medias propuesta"), type: "number" },
        { key: "ratio", label: t("Razón de varianzas propuesta"), type: "number", min: 0, when: (p) => !p.paired },
        alternative(),
        confidence(),
      ],
      defaults: (d) => {
        const m = measures(d), group = columnsOf(d, "text")[0] ?? null;
        return { value: m.at(group ? -1 : 0) ?? "", group, levels: [], second: group ? null : (m[1] ?? null), paired: false, difference: 0, ratio: 1, alternative: "two_sided", confidence: 0.95 };
      },
    },
    "stats.proportions": {
      kind: "stats.proportions",
      fields: [
        { key: "column", label: t("Característica"), type: "column", accept: "any", optional: true, placeholder: t("Escribir los recuentos") },
        { key: "success", label: t("Valor que cuenta como éxito"), type: "level", of: "column", when: (p) => Boolean(p.column) },
        { key: "group", label: t("Grupos"), type: "column", accept: "any", optional: true, placeholder: t("Una sola proporción"), when: (p) => Boolean(p.column) },
        pairLevels((p) => Boolean(p.column && p.group)),
        { key: "successes", label: t("Éxitos de cada muestra"), type: "values", placeholder: "15; 30", when: (p) => !p.column, help: t("Una o dos muestras.") },
        { key: "sizes", label: t("Tamaño de cada muestra"), type: "values", placeholder: "100; 110", when: (p) => !p.column },
        { key: "proportion", label: t("Proporción propuesta"), type: "number", min: 0.0001, max: 0.9999, help: t("Con una sola muestra, entre 0 y 1."), when: (p) => (p.column ? !p.group : (p.sizes ?? []).length < 2) },
        alternative(),
        confidence(),
      ],
      defaults: (d) => {
        const column = columnsOf(d, "text")[0] ?? null;
        return { column, success: null, group: null, levels: [], successes: column ? [] : [15, 30], sizes: column ? [] : [100, 110], proportion: 0.5, alternative: "two_sided", confidence: 0.95 };
      },
    },
    "stats.power": {
      kind: "stats.power",
      fields: [
        { key: "solve", label: t("Calcular"), type: "select", options: [["size", t("Observaciones necesarias")], ["power", t("Potencia de una muestra")], ["effect", t("Efecto mínimo detectable")]] },
        { key: "test", label: t("Contraste"), type: "select", options: [["one_mean", t("Una media o pares")], ["two_means", t("Dos medias")], ["anova", t("Varias medias (ANOVA)")], ["one_proportion", t("Una proporción")], ["two_proportions", t("Dos proporciones")], ["one_rate", t("Una tasa (Poisson)")], ["two_rates", t("Dos tasas (Poisson)")], ["one_sigma", t("Una desviación típica")], ["two_sigmas", t("Dos desviaciones típicas")], ["correlation", t("Correlación")], ["regression", t("Regresión lineal")]] },
        { key: "difference", label: t("Diferencia que se quiere detectar"), type: "number", when: (p) => p.solve !== "effect" && ["one_mean", "two_means"].includes(p.test) },
        { key: "means", label: t("Medias previstas de los grupos"), type: "values", placeholder: "10; 12; 15", when: (p) => p.solve !== "effect" && p.test === "anova" },
        { key: "groups", label: t("Número de grupos"), type: "number", integer: true, min: 2, max: 100, when: (p) => p.solve === "effect" && p.test === "anova" },
        { key: "column", label: t("Desviación típica de una columna"), type: "column", accept: "number", optional: true, placeholder: t("Escribirla"), when: (p) => ofMeans(p) },
        { key: "sd", label: t("Desviación típica"), type: "number", min: 0, when: (p) => ofMeans(p) && !p.column },
        { key: "reference", label: t("Valor de referencia o del primer grupo"), type: "number", min: 0, help: t("Proporción entre 0 y 1, o tasa por unidad."), when: (p) => ofCounts(p) },
        { key: "expected", label: t("Valor que se quiere detectar"), type: "number", min: 0, when: (p) => p.solve !== "effect" && ofCounts(p) },
        { key: "sigma_ratio", label: t("Razón de desviaciones típicas"), type: "number", min: 0, when: (p) => p.solve !== "effect" && ["one_sigma", "two_sigmas"].includes(p.test) },
        { key: "correlation", label: t("Correlación que se quiere detectar"), type: "number", min: -0.9999, max: 0.9999, when: (p) => p.solve !== "effect" && p.test === "correlation" },
        { key: "r2", label: t("R² que se quiere detectar"), type: "number", min: 0.0001, max: 0.9999, when: (p) => p.solve !== "effect" && p.test === "regression" },
        { key: "predictors", label: t("Regresores"), type: "number", integer: true, min: 1, when: (p) => p.test === "regression" },
        { key: "n", label: t("Observaciones de cada grupo"), type: "number", integer: true, min: 2, when: (p) => p.solve !== "size" },
        { key: "power", label: t("Potencia deseada"), type: "select", numeric: true, options: [["0.8", "80 %"], ["0.9", "90 %"], ["0.95", "95 %"], ["0.99", "99 %"]], when: (p) => p.solve !== "power" },
        { key: "ratio", label: t("Tamaño del segundo grupo respecto al primero"), type: "number", min: 0.01, max: 100, when: (p) => String(p.test).startsWith("two_") },
        { key: "one_sided", label: t("Contraste de un solo lado"), type: "toggle", when: (p) => !["anova", "regression"].includes(p.test) },
        confidence(),
      ],
      defaults: () => ({ solve: "size", test: "two_means", difference: 5, means: [10, 12, 15], groups: 3, column: null, sd: 10, reference: 0.5, expected: 0.6, sigma_ratio: 1.5, correlation: 0.3, r2: 0.13, predictors: 3, n: 30, power: 0.8, ratio: 1, one_sided: false, confidence: 0.95 }),
    },
    "stats.precision": {
      kind: "stats.precision",
      fields: [
        { key: "estimate", label: t("Qué se estima"), type: "select", options: [["mean", t("Una media")], ["proportion", t("Una proporción")]] },
        { key: "margin", label: t("Margen de error"), type: "number", min: 0, help: t("Mitad del intervalo. En una proporción, 0,05 son 5 puntos."), when: (p) => !p.n },
        { key: "n", label: t("O margen de una muestra de"), type: "number", integer: true, min: 2, optional: true, placeholder: t("Calcular el tamaño") },
        { key: "column", label: t("Desviación típica de una columna"), type: "column", accept: "number", optional: true, placeholder: t("Escribirla"), when: (p) => p.estimate === "mean" },
        { key: "sd", label: t("Desviación típica"), type: "number", min: 0, when: (p) => p.estimate === "mean" && !p.column },
        { key: "proportion", label: t("Proporción prevista"), type: "number", min: 0.0001, max: 0.9999, help: t("0,5 es el caso más desfavorable."), when: (p) => p.estimate === "proportion" },
        { key: "population", label: t("Tamaño de la población"), type: "number", integer: true, min: 3, optional: true, placeholder: t("Muy grande") },
        confidence(),
      ],
      defaults: () => ({ estimate: "proportion", margin: 0.05, n: null, column: null, sd: 1, proportion: 0.5, population: null, confidence: 0.95 }),
    },
    "stats.tabulation": {
      kind: "stats.tabulation",
      fields: [
        { key: "column", label: t("Variable"), type: "column", accept: "any" },
        { key: "second", label: t("Cruzar con"), type: "column", accept: "any", optional: true },
        { key: "classes", label: t("Número de clases"), type: "number", integer: true, min: 2, max: 200, optional: true, placeholder: t("Automático"), help: t("Agrupa en intervalos una columna numérica."), when: (p) => !p.second },
        { key: "order", label: t("Orden"), type: "select", options: [["label", t("Por valor")], ["frequency", t("Más frecuentes primero")]], when: (p) => !p.second },
      ],
      defaults: (d) => ({ column: columnsOf(d, "text")[0] ?? columnsOf(d, "any")[0] ?? "", second: null, classes: null, order: "label" }),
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
    "quality.control": {
      kind: "quality.control",
      fields: [
        { key: "chart", label: t("Carta"), type: "select", options: [["xbar_r", t("X̄-R: medias y recorridos")], ["xbar_s", t("X̄-S: medias y desviaciones")], ["i_mr", t("I-MR: datos individuales")], ["p", t("p: proporción defectuosa")], ["np", t("np: unidades defectuosas")], ["c", t("c: número de defectos")], ["u", t("u: defectos por unidad")], ["ewma", "EWMA"], ["cusum", "CUSUM"], ["t2", t("T²: varias variables")]] },
        { key: "columns", label: t("Medidas"), type: "columns", accept: "number", when: (p) => !isCount(p), help: t("Con varias columnas cada fila es un subgrupo; en T² son las variables.") },
        subgroup((p) => !isCount(p) && p.chart !== "i_mr" && (p.chart === "t2" || (p.columns ?? []).length < 2)),
        size((p) => !isCount(p) && p.chart !== "i_mr" && !p.subgroup && (p.chart === "t2" || (p.columns ?? []).length < 2)),
        { key: "counts", label: t("Recuentos"), type: "column", accept: "number", when: isCount, help: t("Unidades defectuosas o defectos de cada muestra.") },
        { key: "inspected", label: t("Unidades inspeccionadas"), type: "column", accept: "number", optional: true, placeholder: t("Siempre las mismas"), when: (p) => isCount(p) && p.chart !== "c" },
        { key: "inspected_size", label: t("Unidades por muestra"), type: "number", min: 0, when: (p) => isCount(p) && p.chart !== "c" && !p.inspected },
        { key: "rules", label: t("Reglas"), type: "select", options: [["western_electric", "Western Electric"], ["nelson", "Nelson"], ["limits", t("Solo los límites")]], when: (p) => !["ewma", "cusum", "t2"].includes(p.chart) },
        { key: "lambda", label: t("Peso λ de la última media"), type: "number", min: 0.01, max: 1, step: 0.05, slider: true, when: (p) => p.chart === "ewma" },
        { key: "slack", label: t("Holgura k (σ)"), type: "number", min: 0, when: (p) => p.chart === "cusum" },
        { key: "decision", label: t("Límite de decisión h (σ)"), type: "number", min: 0.1, when: (p) => p.chart === "cusum" },
        { key: "alpha", label: t("Riesgo de falsa alarma"), type: "number", min: 0.0001, max: 0.2, when: (p) => p.chart === "t2" },
        { key: "width", label: t("Anchura de los límites (σ)"), type: "number", min: 0.5, max: 6, when: (p) => !["cusum", "t2"].includes(p.chart) },
        { key: "center", label: t("Centro conocido"), type: "number", optional: true, placeholder: t("Estimar"), when: (p) => p.chart !== "t2" },
        { key: "sigma", label: t("Desviación típica conocida"), type: "number", min: 0, optional: true, placeholder: t("Estimar"), when: (p) => !isCount(p) && p.chart !== "t2" },
      ],
      defaults: (d) => ({ chart: "xbar_r", columns: measures(d).slice(0, 1), subgroup: named(d, SUBGROUP), size: 5, counts: named(d, COUNT, "number") ?? "", inspected: named(d, INSPECTED, "number"), inspected_size: 100, rules: "western_electric", lambda: 0.2, slack: 0.5, decision: 5, alpha: 0.0027, width: 3, center: null, sigma: null }),
    },
    "quality.capability": {
      kind: "quality.capability",
      fields: [
        { key: "columns", label: t("Medidas"), type: "columns", accept: "number", help: t("Con varias columnas cada fila es un subgrupo.") },
        subgroup((p) => (p.columns ?? []).length < 2),
        size((p) => !p.subgroup && (p.columns ?? []).length < 2),
        { key: "lower", label: t("Límite inferior de especificación"), type: "number", optional: true, placeholder: t("Sin límite") },
        { key: "upper", label: t("Límite superior de especificación"), type: "number", optional: true, placeholder: t("Sin límite") },
        { key: "target", label: t("Valor nominal"), type: "number", optional: true, placeholder: t("Opcional: calcula Cpm") },
        { key: "family", label: t("Distribución"), type: "select", options: DISTRIBUTIONS.map((x) => [x.id, x.label]) },
        { key: "within", label: t("Desviación a corto plazo"), type: "select", options: [["pooled", t("Combinada de los subgrupos")], ["range", t("Media de los recorridos")], ["std", t("Media de las desviaciones")], ["moving_range", t("Recorrido móvil")]], when: (p) => p.family === "normal" },
        { key: "goal", label: t("Cpk mínimo exigido"), type: "number", min: 0.1 },
        confidence(),
      ],
      defaults: (d) => ({ columns: measures(d).slice(0, 1), subgroup: named(d, SUBGROUP), size: 5, lower: null, upper: null, target: null, family: "normal", within: "pooled", goal: 1.33, confidence: 0.95 }),
    },
    "quality.gage": {
      kind: "quality.gage",
      fields: [
        { key: "measure", label: t("Medida"), type: "column", accept: "number" },
        { key: "part", label: t("Pieza"), type: "column", accept: "any" },
        { key: "operator", label: t("Operador"), type: "column", accept: "any" },
        { key: "nested", label: t("Cada operador mide piezas distintas"), type: "toggle", help: t("Estudio anidado, como en un ensayo destructivo.") },
        { key: "tolerance", label: t("Tolerancia"), type: "number", min: 0, optional: true, placeholder: t("LSE − LIE") },
        { key: "pool", label: t("Valor p para conservar la interacción"), type: "number", min: 0, max: 1, step: 0.05, when: (p) => !p.nested },
        { key: "multiple", label: t("Desviaciones que abarca la variación"), type: "number", min: 1, max: 10 },
      ],
      defaults: (d) => {
        const measure = measures(d).at(-1) ?? "";
        const rest = columnsOf(d, "any").filter((c) => c !== measure);
        const part = rest.find((c) => /^(pieza|part|muestra)/i.test(c)) ?? rest[0] ?? "";
        return { measure, part, operator: rest.find((c) => /^(operador|operator|inspector|evaluador|appraiser)/i.test(c)) ?? rest.find((c) => c !== part) ?? "", nested: false, tolerance: null, pool: 0.25, multiple: 6 };
      },
    },
    "quality.acceptance": {
      kind: "quality.acceptance",
      fields: [
        { key: "plan", label: t("Inspección"), type: "select", options: [["attributes", t("Por atributos: contar defectuosas")], ["variables", t("Por variables: medir")]] },
        { key: "aql", label: t("Proporción defectuosa aceptable (AQL)"), type: "number", min: 0.00001, max: 0.5, step: 0.001 },
        { key: "ltpd", label: t("Proporción defectuosa rechazable (LTPD)"), type: "number", min: 0.0001, max: 0.99, step: 0.01 },
        { key: "alpha", label: t("Riesgo del productor (α)"), type: "number", min: 0.001, max: 0.49, step: 0.01 },
        { key: "beta", label: t("Riesgo del consumidor (β)"), type: "number", min: 0.001, max: 0.49, step: 0.01 },
        { key: "lot", label: t("Tamaño del lote"), type: "number", integer: true, min: 2, optional: true, placeholder: t("Muy grande") },
        { key: "n", label: t("Tamaño de muestra"), type: "number", integer: true, min: 1, optional: true, placeholder: t("Calcular") },
        { key: "c", label: t("Defectuosas admitidas"), type: "number", integer: true, min: 0, optional: true, placeholder: t("Calcular"), when: (p) => p.plan === "attributes" },
        { key: "k", label: t("Constante de aceptación k"), type: "number", optional: true, placeholder: t("Calcular"), when: (p) => p.plan === "variables" },
        { key: "known_sigma", label: t("Desviación típica conocida"), type: "toggle", when: (p) => p.plan === "variables" },
      ],
      defaults: () => ({ plan: "attributes", aql: 0.01, ltpd: 0.06, alpha: 0.05, beta: 0.1, lot: null, n: null, c: null, k: null, known_sigma: false }),
    },
    "quality.life": {
      kind: "quality.life",
      fields: [
        ...lives(),
        { key: "distribution", label: t("Distribución"), type: "select", options: [["weibull", t("Weibull de 2 parámetros")], ["weibull3", t("Weibull de 3 parámetros")], ["exponential", t("Exponencial")], ["lognormal", t("Lognormal")], ["loglogistic", t("Log-logística")]] },
        { key: "percentiles", label: t("Percentiles (% de fallos)"), type: "values", min: 0, max: 100, help: t("El 10 da la vida B10.") },
        { key: "times", label: t("Fiabilidad en los tiempos"), type: "values", placeholder: "500; 1000" },
        confidence(),
      ],
      defaults: (d) => ({ ...lifeStart(d), distribution: "weibull", percentiles: [1, 5, 10, 50, 90], times: [], confidence: 0.95 }),
    },
    "quality.survival": {
      kind: "quality.survival",
      fields: [...lives(), confidence()],
      defaults: (d) => ({ ...lifeStart(d), confidence: 0.95 }),
    },
    "quality.cox": {
      kind: "quality.cox",
      fields: [
        { key: "time", label: t("Tiempo"), type: "column", accept: "number", help: t("Hasta el evento o hasta el final de la observación.") },
        { key: "entry", label: t("Entrada en observación"), type: "column", accept: "number", optional: true, placeholder: t("Todas desde el origen"), help: t("Para entradas tardías o covariables que cambian: una fila por periodo, de la entrada al tiempo.") },
        { key: "status", label: t("Estado al terminar"), type: "column", accept: "any", optional: true, placeholder: t("Todas con evento") },
        { key: "failed", label: t("Valor que significa evento"), type: "level", of: "status", prefer: FAILED, when: (p) => Boolean(p.status), help: t("Las demás filas quedan censuradas.") },
        { key: "covariates", label: t("Covariables"), type: "columns", accept: "any" },
        { key: "categorical", label: t("Números tratados como categorías"), type: "columns", from: "covariates", accept: "number", when: (p) => p.covariates?.length > 0 },
        { key: "references", label: t("Nivel de referencia"), type: "references" },
        { key: "interactions", label: t("Interacciones"), type: "products", when: (p) => (p.covariates?.length ?? 0) + (p.strata?.length ?? 0) > 1 },
        { key: "strata", label: t("Estratos"), type: "columns", accept: "any", help: t("Cada combinación tiene su propio riesgo basal, sin estimar su efecto.") },
        { key: "time_varying", label: t("Efectos que cambian con el tiempo"), type: "columns", from: "covariates", accept: "any", when: (p) => p.covariates?.length > 0 },
        { key: "time_function", label: t("Forma del cambio"), type: "select", options: [["log", t("Con el logaritmo del tiempo")], ["linear", t("Lineal con el tiempo")]], when: (p) => p.time_varying?.length > 0 },
        { key: "profiles", label: t("Perfiles para predecir"), type: "profiles", naming: (n) => t("Perfil {}", n), help: t("Lo que quede vacío toma la media o el nivel de referencia.") },
        { key: "times", label: t("Supervivencia en los tiempos"), type: "values", placeholder: t("Cuartiles de los eventos") },
        { key: "ties", label: t("Eventos empatados"), type: "select", options: [["efron", "Efron"], ["breslow", "Breslow"]] },
        { key: "transform", label: t("Tiempo en el contraste de riesgos proporcionales"), type: "select", options: [["km", t("Uno menos Kaplan-Meier")], ["identity", t("Sin transformar")], ["rank", t("Rango")], ["log", t("Logaritmo")]] },
        { key: "id", label: t("Identificador del sujeto"), type: "column", accept: "any", optional: true, help: t("Necesario si un sujeto ocupa varias filas.") },
        { key: "robust", label: t("Errores típicos robustos"), type: "toggle", help: t("Agrupados por el identificador, si se indica.") },
        confidence(),
      ],
      defaults: (d) => {
        const { time, status, covariates, limits, id } = survivors(d);
        return { time: limits?.[1] ?? time, entry: limits?.[0] ?? null, status, failed: null, covariates, categorical: [], references: {}, interactions: [], strata: [], time_varying: [], time_function: "log", profiles: [], times: [], ties: "efron", transform: "km", id, robust: false, confidence: 0.95 };
      },
    },
    "quality.life_regression": {
      kind: "quality.life_regression",
      fields: [
        { key: "time", label: t("Duración o inicio del intervalo"), type: "column", accept: "number" },
        { key: "upper", label: t("Final del intervalo"), type: "column", accept: "number", optional: true, placeholder: t("No hay intervalos"), help: t("Sin final, la unidad seguía en marcha; sin inicio, falló antes del final; iguales, el tiempo es exacto.") },
        { key: "status", label: t("Estado al terminar"), type: "column", accept: "any", optional: true, placeholder: t("Todas fallaron"), when: (p) => !p.upper },
        { key: "failed", label: t("Valor que indica fallo"), type: "level", of: "status", prefer: FAILED, when: (p) => Boolean(p.status) && !p.upper, help: t("Las demás filas son unidades retiradas sin fallo (censuradas).") },
        { key: "left", label: t("Valor que indica fallo anterior"), type: "level", of: "status", optional: true, placeholder: t("Ninguno"), when: (p) => Boolean(p.status) && !p.upper, help: t("La unidad ya había fallado al mirarla: censura por la izquierda.") },
        { key: "covariates", label: t("Covariables"), type: "columns", accept: "any" },
        { key: "categorical", label: t("Números tratados como categorías"), type: "columns", from: "covariates", accept: "number", when: (p) => p.covariates?.length > 0 },
        { key: "changes", label: t("Transformación de la carga"), type: "changes" },
        { key: "references", label: t("Nivel de referencia"), type: "references" },
        { key: "interactions", label: t("Interacciones"), type: "products", when: (p) => p.covariates?.length > 1 },
        { key: "distribution", label: t("Distribución"), type: "select", options: [["weibull", "Weibull"], ["exponential", t("Exponencial")], ["lognormal", t("Lognormal")], ["loglogistic", t("Log-logística")]] },
        { key: "profiles", label: t("Condiciones para predecir"), type: "profiles", naming: (n) => (n === 1 ? t("Uso") : t("Condición {}", n)), help: t("Los factores de aceleración se refieren a la primera. Lo que quede vacío toma la media o el nivel de referencia.") },
        { key: "percentiles", label: t("Percentiles (% de fallos)"), type: "values", min: 0, max: 100, help: t("El 10 da la vida B10.") },
        { key: "times", label: t("Fiabilidad en los tiempos"), type: "values", placeholder: "500; 1000" },
        confidence(),
      ],
      defaults: (d) => {
        const { time, limits, status, covariates } = survivors(d);
        const numbers = covariates.filter((c) => columnsOf(d, "number").includes(c));
        const changes = Object.fromEntries([...numbers.filter((c) => HEAT.test(c)).map((c) => [c, "arrhenius_celsius"]), ...numbers.filter((c) => STRESS.test(c)).map((c) => [c, "inverse_power"])]);
        return { time: limits?.[0] ?? time, upper: limits?.[1] ?? null, status, failed: null, left: null, covariates, categorical: [], references: {}, interactions: [], changes, distribution: "weibull", profiles: [], percentiles: [1, 10, 50, 90], times: [], confidence: 0.95 };
      },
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
        { key: "comparison", label: t("Intervalos y comparaciones"), type: "select", options: [["lsd", "LSD"], ["tukey", "Tukey HSD"], ["bonferroni", "Bonferroni"], ["scheffe", t("Scheffé")], ["dunnett", t("Dunnett (frente a un control)")]] },
        { key: "controls", label: t("Nivel de control"), type: "references", when: (p) => p.comparison === "dunnett" && p.factors?.length > 0 },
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
    "models.screening": {
      kind: "models.screening",
      fields: [
        { key: "response", label: t("Respuesta"), type: "column", accept: "number" },
        { key: "factors", label: t("Factores"), type: "columns", accept: "any", help: t("De dos niveles; los numéricos admiten puntos centrales.") },
        { key: "order", label: t("Efectos"), type: "select", numeric: true, options: [["1", t("Solo efectos simples")], ["2", t("Simples e interacciones dobles")], ["3", t("Hasta interacciones triples")], ["4", t("Hasta interacciones cuádruples")]] },
        { key: "goal", label: t("Condiciones óptimas"), type: "select", options: [["max", t("Maximizar la respuesta")], ["min", t("Minimizar la respuesta")], ["none", t("No buscar")]] },
        alpha(),
      ],
      defaults: (d) => { const { response, factors } = experiment(d); return { response, factors, order: 2, goal: "max", alpha: 0.05 }; },
    },
    "models.surface": {
      kind: "models.surface",
      fields: [
        { key: "response", label: t("Respuesta"), type: "column", accept: "number" },
        { key: "factors", label: t("Factores"), type: "columns", accept: "number" },
        surfaceOrder(),
        ...goalFields(),
        alpha(),
      ],
      defaults: (d) => { const { response, factors } = optimise(d); return { response, factors, order: "quadratic", goal: "max", target: null, alpha: 0.05 }; },
    },
    "models.desirability": {
      kind: "models.desirability",
      fields: [
        { key: "responses", label: t("Respuestas y objetivos"), type: "goals" },
        { key: "factors", label: t("Factores"), type: "columns", accept: "number" },
        surfaceOrder(),
        alpha(),
      ],
      defaults: (d) => {
        const { factors, responses } = optimise(d);
        return { responses: responses.slice(0, 4).map((column) => ({ column, goal: "max", low: null, target: null, high: null, weight: 1, importance: 1 })), factors, order: "quadratic", alpha: 0.05 };
      },
    },
    "models.mixture": {
      kind: "models.mixture",
      fields: [
        { key: "response", label: t("Respuesta"), type: "column", accept: "number" },
        { key: "components", label: t("Componentes"), type: "columns", accept: "number", help: t("Deben sumar lo mismo en todas las filas.") },
        { key: "model", label: t("Modelo"), type: "select", options: [["linear", t("Lineal")], ["quadratic", t("Cuadrático")], ["special_cubic", t("Cúbico especial")]] },
        ...goalFields(),
        alpha(),
      ],
      defaults: (d) => { const { response, factors } = optimise(d); return { response, components: factors, model: "quadratic", goal: "max", target: null, alpha: 0.05 }; },
    },
    "models.taguchi": {
      kind: "models.taguchi",
      fields: [
        { key: "responses", label: t("Respuestas"), type: "columns", accept: "number", help: t("Una columna por cada repetición o condición de ruido.") },
        { key: "factors", label: t("Factores"), type: "columns", accept: "any" },
        { key: "signal", label: t("Razón señal/ruido"), type: "select", options: [["larger", t("Mayor es mejor")], ["smaller", t("Menor es mejor")], ["nominal", t("Nominal es mejor")]] },
      ],
      defaults: (d) => {
        const { factors, orders, response } = experiment(d);
        const names = columnsOf(d, "number"), after = orders.length ? names.filter((n) => !orders.includes(n) && !factors.includes(n)) : [];
        return { responses: after.length ? after : [response], factors: factors.filter((f) => !after.includes(f)), signal: "larger" };
      },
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
        return { formula: startFormula(d, 8), direction: "backward", criterion: "p", p_enter: 0.05, p_remove: 0.1 };
      },
    },
    "models.subsets": {
      kind: "models.subsets",
      fields: [
        { key: "formula", label: t("Fórmula con todos los candidatos"), type: "formula", help: t("Hasta 20 términos.") },
        { key: "criterion", label: t("Criterio"), type: "select", options: [["adjusted_r2", t("R² ajustado")], ["cp", t("Cp de Mallows")], ["aic", "AIC"], ["bic", "BIC"]] },
        { key: "per_size", label: t("Modelos de cada tamaño"), type: "number", integer: true, min: 1, max: 50 },
      ],
      defaults: (d) => ({ formula: startFormula(d, 8), criterion: "adjusted_r2", per_size: 5 }),
    },
    "models.simple": {
      kind: "models.simple",
      fields: [...xy(), { key: "model", label: t("Modelo"), type: "select", options: [["auto", t("El que mejor ajuste")], ...curves()] }, alpha()],
      defaults: (d) => ({ ...startXy(d), model: "auto", alpha: 0.05 }),
    },
    "models.polynomial": {
      kind: "models.polynomial",
      fields: [...xy(), { key: "degree", label: t("Grado"), type: "number", integer: true, min: 1, max: 8, step: 1, slider: true }, alpha()],
      defaults: (d) => ({ ...startXy(d), degree: 2, alpha: 0.05 }),
    },
    "models.nonlinear": {
      kind: "models.nonlinear",
      fields: [
        { key: "response", label: t("Respuesta"), type: "column", accept: "number" },
        { key: "expression", label: t("Expresión"), type: "text", placeholder: "a*(1 - exp(-b*x))", help: t("Usa los nombres de las columnas; los demás nombres son parámetros que se estiman.") },
        { key: "start", label: t("Valores iniciales"), type: "text", placeholder: "a = 500; b = 0.01", help: t("Opcional: los que falten se buscan solos.") },
        alpha(),
      ],
      defaults: (d) => {
        const { x, y } = startXy(d);
        return { response: y, expression: x ? `a + b*${quoted(x)}^c` : "", start: "", alpha: 0.05 };
      },
    },
    "models.robust": {
      kind: "models.robust",
      fields: [
        { key: "formula", label: t("Fórmula"), type: "formula" },
        { key: "method", label: t("Función de peso"), type: "select", options: [["huber", "Huber"], ["bisquare", t("Bicuadrada de Tukey")]] },
        alpha(),
      ],
      defaults: (d) => ({ formula: startFormula(d, 3), method: "huber", alpha: 0.05 }),
    },
    "models.poisson": {
      kind: "models.poisson",
      fields: [
        { key: "formula", label: t("Fórmula"), type: "formula", help: t("La respuesta debe ser un recuento.") },
        { key: "exposure", label: t("Exposición"), type: "column", accept: "number", optional: true, help: t("Tiempo, superficie o tamaño al que se refiere cada recuento.") },
        { key: "overdispersion", label: t("Corregir la dispersión"), type: "toggle", ribbon: true, help: t("Ajusta los errores típicos a la varianza observada.") },
        alpha(),
      ],
      defaults: (d) => {
        const counts = (d?.columns ?? []).filter((c) => c.kind === "integer").map((c) => c.name);
        return { formula: startFormula(d, 3, counts.filter((c) => measures(d).includes(c)).at(-1)), exposure: null, overdispersion: false, alpha: 0.05 };
      },
    },
    "models.probit": {
      kind: "models.probit",
      fields: [
        { key: "formula", label: t("Fórmula"), type: "formula", help: t("La respuesta debe tener dos valores.") },
        { key: "threshold", label: t("Umbral de clasificación"), type: "number", min: 0.01, max: 0.99, step: 0.01, slider: true },
        alpha(),
      ],
      // One predictor, so that the curve can be drawn.
      defaults: (d) => ({ formula: METHODS["models.logistic"].defaults(d).formula.split(" + ")[0], threshold: 0.5, alpha: 0.05 }),
    },
    "models.general": {
      kind: "models.general",
      fields: [
        { key: "response", label: t("Respuesta"), type: "column", accept: "number" },
        { key: "factors", label: t("Factores"), type: "columns", accept: "any" },
        { key: "covariates", label: t("Covariables"), type: "columns", accept: "number" },
        { key: "random", label: t("Factores aleatorios"), type: "columns", accept: "any", from: "factors", help: t("Sus niveles son una muestra de otros posibles: operarios, lotes, sujetos.") },
        { key: "nested", label: t("Anidamientos"), type: "texts", placeholder: "lote(proveedor)", help: t("El factor de fuera va entre paréntesis.") },
        { key: "order", label: t("Interacciones"), type: "select", numeric: true, options: [["1", t("Ninguna")], ["2", t("De dos factores")], ["3", t("De hasta tres factores")]] },
        { key: "slopes", label: t("Pendientes distintas en cada grupo"), type: "toggle", when: (p) => (p.covariates ?? []).length > 0 },
        { key: "excluded", label: t("Efectos excluidos"), type: "texts", placeholder: "maquina:turno" },
        alpha(),
      ],
      defaults: (d) => ({ response: measures(d).at(-1) ?? "", factors: columnsOf(d, "text").slice(0, 2), covariates: [], random: [], nested: [], order: 2, slopes: false, excluded: [], alpha: 0.05 }),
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
        const x = measures(d).filter((c) => c !== y).slice(0, 2);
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
    "models.factors": {
      kind: "models.factors",
      fields: [
        { key: "columns", label: t("Variables"), type: "columns", accept: "number" },
        { key: "factors", label: t("Número de factores"), type: "number", integer: true, min: 1, optional: true, placeholder: t("Autovalor mayor que 1") },
        { key: "extraction", label: t("Extracción"), type: "select", options: [["ml", t("Máxima verosimilitud")], ["minres", t("Mínimos residuos")], ["components", t("Componentes principales")]] },
        { key: "rotation", label: t("Rotación"), type: "select", options: [["varimax", "Varimax"], ["quartimax", "Quartimax"], ["promax", t("Promax (factores correlacionados)")], ["none", t("Sin rotar")]] },
        colour(),
      ],
      defaults: (d) => ({ columns: quantities(d), factors: null, extraction: "ml", rotation: "varimax", group: columnsOf(d, "text")[0] ?? null }),
    },
    "models.discriminant": {
      kind: "models.discriminant",
      fields: [
        { key: "group", label: t("Grupo que se quiere predecir"), type: "column", accept: "any", help: t("Las filas sin grupo se clasifican con la regla obtenida.") },
        { key: "columns", label: t("Variables"), type: "columns", accept: "number" },
        { key: "priors", label: t("Probabilidad previa de cada grupo"), type: "select", options: [["proportional", t("Según su tamaño")], ["equal", t("La misma")]] },
        { key: "quadratic", label: t("Regla cuadrática"), type: "toggle", ribbon: true, help: t("Cada grupo con su propia matriz de covarianzas.") },
      ],
      defaults: (d) => ({ group: columnsOf(d, "text")[0] ?? "", columns: quantities(d), priors: "proportional", quadratic: false }),
    },
    "models.correspondence": {
      kind: "models.correspondence",
      fields: [
        { key: "columns", label: t("Categorías"), type: "columns", accept: "any", help: t("Con más de dos columnas el análisis es múltiple.") },
        { key: "count", label: t("Número de casos de cada fila"), type: "column", accept: "number", optional: true, placeholder: t("Uno por fila") },
      ],
      defaults: (d) => ({ columns: columnsOf(d, "text").slice(d && columnsOf(d, "text").length > 2 ? 1 : 0).slice(0, 2), count: null }),
    },
    "models.canonical": {
      kind: "models.canonical",
      fields: [
        { key: "x", label: t("Primer conjunto"), type: "columns", accept: "number" },
        { key: "y", label: t("Segundo conjunto"), type: "columns", accept: "number" },
        colour(),
      ],
      defaults: (d) => {
        const all = quantities(d);
        const last = all.length > 5 ? 3 : Math.max(1, Math.floor(all.length / 2));
        return { x: all.slice(0, -last), y: all.slice(-last), group: columnsOf(d, "text")[0] ?? null };
      },
    },
    "models.pls": {
      kind: "models.pls",
      fields: [
        { key: "y", label: t("Respuestas"), type: "columns", accept: "number" },
        { key: "x", label: t("Predictores"), type: "columns", accept: "number", help: t("Pueden ser muchos y estar muy correlacionados.") },
        { key: "components", label: t("Componentes"), type: "number", integer: true, min: 1, optional: true, placeholder: t("Los que mejor predicen") },
        colour(),
      ],
      defaults: (d) => {
        const all = quantities(d);
        const y = measures(d).filter((n) => all.includes(n)).at(-1) ?? all.at(-1);
        return { y: y ? [y] : [], x: all.filter((n) => n !== y), components: null, group: columnsOf(d, "text")[0] ?? null };
      },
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
        { key: "method", label: t("Método"), type: "select", options: [["auto", t("Mejor en validación")], ["arima", "ARIMA / SARIMA"], ["ets", t("Suavizado exponencial (ETS)")], ["mstl_ets", "MSTL + ETS"], ["random_walk", t("Paseo aleatorio")], ["drift", t("Paseo aleatorio con deriva")], ["seasonal_naive", t("Paseo aleatorio estacional")], ["mean", t("Media constante")], ["trend", t("Tendencia lineal")], ["moving_average", t("Media móvil")], ["exponential", t("Suavizado exponencial simple")], ["holt", t("Holt (nivel y tendencia)")], ["holt_winters", t("Holt-Winters aditivo")], ["holt_winters_multiplicative", t("Holt-Winters multiplicativo")]] },
        { key: "window", label: t("Observaciones de la media"), type: "number", integer: true, min: 1, optional: true, placeholder: t("Un ciclo, o 3"), when: (p) => ["auto", "moving_average"].includes(p.method) },
        { key: "horizon", label: t("Periodos futuros"), type: "number", integer: true, min: 1, max: 1000 },
        { key: "holdout", label: t("Reservar para validar"), type: "number", integer: true, min: 0, max: 365, slider: true, optional: true, placeholder: t("Automático") },
        { key: "periods", label: t("Periodos estacionales"), type: "numbers", placeholder: t("Detectar") },
        { key: "order", label: t("Órdenes ARIMA"), type: "order", when: (p) => p.method === "arima" },
        { key: "exog", label: t("Variables explicativas (ARIMAX)"), type: "columns", accept: "number", when: (p) => p.method === "arima" },
      ],
      defaults: (d) => ({ value: measures(d)[0] ?? "", time: dateOf(d), method: "auto", window: null, horizon: 30, holdout: null, periods: [], order: null, exog: [], future_exog: [] }),
    },
    "models.smoothing": {
      kind: "models.smoothing",
      fields: [
        { key: "value", label: t("Serie"), type: "column", accept: "number" },
        time(),
        { key: "method", label: t("Media"), type: "select", options: [["centred", t("Centrada")], ["trailing", t("De las últimas observaciones")], ["weighted", t("Ponderada, con más peso a las recientes")], ["exponential", t("Exponencial")], ["median", t("Mediana (resiste atípicos)")], ["spencer", t("Spencer de 15 puntos")]] },
        { key: "window", label: t("Observaciones de la media"), type: "number", integer: true, min: 2, when: (p) => !["exponential", "spencer"].includes(p.method) },
        { key: "alpha", label: t("Peso de la última observación"), type: "number", min: 0.01, max: 1, step: 0.01, slider: true, when: (p) => p.method === "exponential" },
      ],
      defaults: (d) => ({ value: measures(d)[0] ?? "", time: dateOf(d), method: "centred", window: 5, alpha: 0.3 }),
    },
    "models.regression_tests": {
      kind: "models.regression_tests",
      fields: [
        { key: "formula", label: t("Fórmula"), type: "formula" },
        time(),
        { key: "lags", label: t("Retardos de la autocorrelación"), type: "number", integer: true, min: 1, optional: true, placeholder: t("Automático") },
        { key: "break_at", label: t("Posible ruptura (Chow)"), type: "text", optional: true, placeholder: "2008-01-01", help: t("Primer momento de la segunda parte: una fecha, un valor de la columna de orden o una posición.") },
        { key: "group", label: t("O comparar dos grupos (Chow)"), type: "column", accept: "any", optional: true, when: (p) => !p.break_at },
      ],
      defaults: (d) => {
        const [y, ...x] = econ(d);
        return { formula: y ? `${quoted(y)} ~ ${x.slice(0, 3).map(quoted).join(" + ") || "1"}` : "", time: dateOf(d), lags: null, break_at: null, group: null };
      },
    },
    "models.granger": {
      kind: "models.granger",
      fields: [{ key: "columns", label: t("Series"), type: "columns", accept: "number" }, time(), changeOf(), lagsOf()],
      defaults: (d) => ({ columns: seriesOf(d, 4), time: dateOf(d), change: "diff", lags: null }),
    },
    "models.cointegration": {
      kind: "models.cointegration",
      fields: [
        { key: "columns", label: t("Series"), type: "columns", accept: "number", help: t("La primera es la que se explica a largo plazo.") },
        time(),
        { key: "log", label: t("Usar logaritmos"), type: "toggle", ribbon: true, help: t("Los coeficientes pasan a ser elasticidades.") },
        lagsOf(),
      ],
      defaults: (d) => ({ columns: seriesOf(d, 2), time: dateOf(d), log: false, lags: null }),
    },
    "models.var": {
      kind: "models.var",
      fields: [
        { key: "columns", label: t("Series"), type: "columns", accept: "number", help: t("En orden: primero las que reaccionan más despacio.") },
        time(),
        changeOf(),
        lagsOf(),
        { key: "horizon", label: t("Periodos futuros"), type: "number", integer: true, min: 1, max: 60 },
      ],
      defaults: (d) => ({ columns: seriesOf(d, 3), time: dateOf(d), change: "diff", lags: null, horizon: 12 }),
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
  /** Analyses that share a button; the item takes the kind of the first one. */
  menu?: RibbonItem[];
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
          { label: t("Frecuencias"), icon: ListOrdered, kind: "stats.tabulation" },
          { label: t("Normalidad"), icon: Activity, kind: "stats.normality" },
          {
            label: t("Distribución"), icon: AreaChart, kind: "stats.fit_distribution",
            menu: [
              { label: t("Ajuste de distribución"), icon: AreaChart, kind: "stats.fit_distribution" },
              { label: t("Un valor anómalo (Grubbs)"), icon: ScanSearch, kind: "stats.outliers", preset: { method: "grubbs" } },
              { label: t("Varios valores anómalos (ESD)"), icon: ScanSearch, kind: "stats.outliers", preset: { method: "esd" } },
            ],
          },
        ],
      },
      {
        label: t("Inferencia"),
        items: [
          { label: t("Intervalos"), icon: Spline, kind: "stats.intervals" },
          { label: t("Calculadora"), icon: Calculator, kind: "stats.distribution" },
          {
            label: t("Contrastes"), icon: Scale, kind: "stats.one_sample",
            menu: [
              { label: t("Una muestra"), icon: Scale, kind: "stats.one_sample" },
              { label: t("Dos muestras"), icon: GitCompare, kind: "stats.two_sample" },
              { label: t("Proporciones"), icon: PieChart, kind: "stats.proportions" },
            ],
          },
          {
            label: t("Potencia"), icon: Target, kind: "stats.power",
            menu: [
              { label: t("Para un contraste (potencia)"), icon: Target, kind: "stats.power" },
              { label: t("Para estimar con un margen de error"), icon: Spline, kind: "stats.precision" },
            ],
          },
        ],
      },
      {
        label: t("Comparación de grupos"),
        items: [
          { label: t("Automático"), icon: Wand2, kind: "stats.hypothesis_test", preset: { test: "auto" } },
          { label: t("Medias"), icon: Sigma, kind: "stats.hypothesis_test", preset: { test: "t_welch" } },
          { label: "ANOVA", icon: BarChart3, kind: "stats.hypothesis_test", preset: { test: "anova" } },
          {
            label: t("No paramétrico"), icon: Shuffle, kind: "stats.hypothesis_test",
            menu: [
              { label: t("Grupos independientes (Kruskal-Wallis)"), icon: Shuffle, kind: "stats.hypothesis_test", preset: { test: "kruskal_wallis" } },
              { label: t("Medidas repetidas (Friedman)"), icon: Repeat, kind: "stats.repeated", preset: { test: "friedman" } },
              { label: t("Dos medidas de sí o no (McNemar)"), icon: GitCompare, kind: "stats.repeated", preset: { test: "mcnemar" } },
              { label: t("Varias medidas de sí o no (Q de Cochran)"), icon: ListChecks, kind: "stats.repeated", preset: { test: "cochran" } },
            ],
          },
        ],
      },
      {
        label: t("Asociación"),
        items: [
          { label: t("Contingencia"), icon: Split, kind: "stats.hypothesis_test", preset: { test: "chi_square" } },
          { label: t("Correlación"), icon: Grid3x3, kind: "stats.correlation" },
          {
            label: t("Acuerdo"), icon: Users, kind: "stats.agreement",
            menu: [
              { label: t("Acuerdo entre evaluadores (kappa)"), icon: Users, kind: "stats.agreement" },
              { label: t("Fiabilidad de una escala (alfa)"), icon: ClipboardCheck, kind: "stats.reliability" },
            ],
          },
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
          { label: t("Modelo general"), icon: Network, kind: "models.general" },
          {
            label: t("Comprobar"), icon: ListChecks, kind: "models.transformations",
            menu: [
              { label: t("Transformaciones"), icon: SquareFunction, kind: "models.transformations" },
              { label: t("Mitad de datos"), icon: SplitSquareHorizontal, kind: "models.anova_halves" },
            ],
          },
        ],
      },
      {
        label: t("Optimización"),
        items: [
          { label: t("Cribado de efectos"), icon: ListOrdered, kind: "models.screening" },
          {
            label: t("Superficie"), icon: Mountain, kind: "models.surface",
            menu: [
              { label: t("Superficie de respuesta"), icon: Mountain, kind: "models.surface" },
              { label: t("Deseabilidad"), icon: Target, kind: "models.desirability" },
            ],
          },
          { label: t("Mezclas"), icon: Triangle, kind: "models.mixture" },
          { label: "Taguchi", icon: Radio, kind: "models.taguchi" },
        ],
      },
    ],
    calidad: [
      {
        label: t("Cartas de control"),
        items: [
          {
            label: t("Medidas"), icon: Activity, kind: "quality.control",
            menu: [
              { label: "X̄-R", icon: Activity, kind: "quality.control", preset: { chart: "xbar_r" } },
              { label: "X̄-S", icon: Activity, kind: "quality.control", preset: { chart: "xbar_s" } },
              { label: t("I-MR (individuales)"), icon: LineChart, kind: "quality.control", preset: { chart: "i_mr" } },
              { label: t("T² (varias variables)"), icon: Grid3x3, kind: "quality.control", preset: { chart: "t2" } },
            ],
          },
          {
            label: t("Atributos"), icon: ListOrdered, kind: "quality.control",
            menu: [
              { label: t("p (proporción)"), icon: PieChart, kind: "quality.control", preset: { chart: "p" } },
              { label: t("np (unidades)"), icon: BarChart3, kind: "quality.control", preset: { chart: "np" } },
              { label: t("c (defectos)"), icon: BarChart3, kind: "quality.control", preset: { chart: "c" } },
              { label: t("u (defectos por unidad)"), icon: BarChart3, kind: "quality.control", preset: { chart: "u" } },
            ],
          },
          {
            label: t("Cambios pequeños"), icon: TrendingUp, kind: "quality.control",
            menu: [
              { label: "EWMA", icon: Spline, kind: "quality.control", preset: { chart: "ewma" } },
              { label: "CUSUM", icon: TrendingUp, kind: "quality.control", preset: { chart: "cusum" } },
            ],
          },
        ],
      },
      {
        label: t("Proceso y medida"),
        items: [
          { label: t("Capacidad"), icon: Target, kind: "quality.capability" },
          { label: t("Estudio R&R"), icon: Ruler, kind: "quality.gage" },
        ],
      },
      {
        label: t("Fiabilidad"),
        items: [
          { label: t("Vida útil"), icon: Hourglass, kind: "quality.life" },
          { label: t("Supervivencia"), icon: ChartNoAxesColumnDecreasing, kind: "quality.survival" },
          { label: t("Regresión de Cox"), icon: HeartPulse, kind: "quality.cox" },
          { label: t("Vida con covariables"), icon: Gauge, kind: "quality.life_regression" },
        ],
      },
      {
        label: t("Recepción"),
        items: [{ label: t("Muestreo de aceptación"), icon: PackageCheck, kind: "quality.acceptance" }],
      },
    ],
    modelos: [
      {
        label: t("Regresión"),
        items: [
          { label: t("Lineal"), icon: TrendingUp, kind: "models.regression", preset: { method: "ols" } },
          {
            label: t("Curvas"), icon: Spline, kind: "models.simple",
            menu: [
              { label: t("Simple (27 modelos)"), icon: ChartScatter, kind: "models.simple" },
              { label: t("Polinomial"), icon: Spline, kind: "models.polynomial" },
              { label: t("No lineal"), icon: SquareFunction, kind: "models.nonlinear" },
            ],
          },
          {
            label: t("Categorías"), icon: GitFork, kind: "models.logistic",
            menu: [
              { label: t("Logística"), icon: GitFork, kind: "models.logistic" },
              { label: "Probit", icon: AreaChart, kind: "models.probit" },
              { label: t("Poisson (recuentos)"), icon: BarChart3, kind: "models.poisson" },
            ],
          },
          {
            label: t("Variantes"), icon: ChartNoAxesCombined, kind: "models.robust",
            menu: [
              { label: t("Regularizada"), icon: ChartNoAxesCombined, kind: "models.regression", preset: { method: "elastic_net" } },
              { label: t("Robusta"), icon: Activity, kind: "models.robust" },
            ],
          },
          {
            label: t("Selección"), icon: ListChecks, kind: "models.selection",
            menu: [
              { label: t("Paso a paso"), icon: ListChecks, kind: "models.selection" },
              { label: t("Todos los subconjuntos"), icon: Boxes, kind: "models.subsets" },
              { label: t("Comparar modelos"), icon: GitCompare, kind: "models.compare" },
            ],
          },
        ],
      },
      {
        label: t("Multivariante"),
        items: [
          { label: "PCA", icon: ChartScatter, kind: "models.pca" },
          { label: t("Análisis factorial"), icon: Combine, kind: "models.factors" },
          {
            label: t("Agrupar"), icon: CircleDot, kind: "models.cluster",
            menu: [
              { label: "K-Means", icon: CircleDot, kind: "models.cluster", preset: { method: "kmeans" } },
              { label: t("Jerárquico"), icon: Network, kind: "models.cluster", preset: { method: "hierarchical" } },
              { label: "DBSCAN", icon: Boxes, kind: "models.cluster", preset: { method: "dbscan" } },
              { label: t("Discriminante"), icon: Split, kind: "models.discriminant" },
            ],
          },
          {
            label: t("Relacionar"), icon: Link2, kind: "models.correspondence",
            menu: [
              { label: t("Correspondencias"), icon: Grid3x3, kind: "models.correspondence" },
              { label: t("Correlación canónica"), icon: Link2, kind: "models.canonical" },
              { label: t("Mínimos cuadrados parciales (PLS)"), icon: TrendingUp, kind: "models.pls" },
            ],
          },
        ],
      },
      {
        label: t("Series temporales"),
        items: [
          {
            label: t("Explorar"), icon: Layers, kind: "models.decompose",
            menu: [
              { label: t("Descomponer"), icon: Layers, kind: "models.decompose" },
              { label: t("Medias móviles"), icon: Spline, kind: "models.smoothing" },
            ],
          },
          { label: t("Pronóstico"), icon: LineChart, kind: "models.forecast" },
          { label: t("Volatilidad"), icon: Waves, kind: "models.garch" },
          {
            label: t("Econometría"), icon: Network, kind: "models.regression_tests",
            menu: [
              { label: t("Contrastes (White, Chow, RESET)"), icon: ListChecks, kind: "models.regression_tests" },
              { label: t("Causalidad de Granger"), icon: Network, kind: "models.granger" },
              { label: t("Cointegración"), icon: Link2, kind: "models.cointegration" },
              { label: t("Varias series (VAR)"), icon: Waves, kind: "models.var" },
            ],
          },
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
    "stats.repeated": t("Medidas repetidas"),
    "stats.agreement": t("Acuerdo entre evaluadores"),
    "stats.reliability": t("Fiabilidad de una escala"),
    "stats.outliers": t("Valores anómalos"),
    "stats.one_sample": t("Contrastes de una muestra"),
    "stats.two_sample": t("Comparación de dos muestras"),
    "stats.proportions": t("Contrastes de proporciones"),
    "stats.power": t("Tamaño de muestra y potencia"),
    "stats.precision": t("Tamaño de muestra para estimar"),
    "stats.tabulation": t("Tablas de frecuencias"),
    "stats.intervals": t("Intervalos de confianza"),
    "stats.distribution": t("Calculadora de distribuciones"),
    "quality.control": t("Carta de control"),
    "quality.capability": t("Capacidad del proceso"),
    "quality.gage": t("Estudio R&R"),
    "quality.acceptance": t("Muestreo de aceptación"),
    "quality.life": t("Vida útil"),
    "quality.survival": t("Supervivencia"),
    "quality.cox": t("Regresión de Cox"),
    "quality.life_regression": t("Regresión de datos de vida"),
    "models.balance": t("Equilibrio de los órdenes"),
    "models.anova": t("ANOVA multifactorial"),
    "models.transformations": t("Transformaciones de la respuesta"),
    "models.anova_halves": t("ANOVA con la mitad de los datos"),
    "models.screening": t("Cribado de efectos"),
    "models.surface": t("Superficie de respuesta"),
    "models.desirability": t("Deseabilidad"),
    "models.mixture": t("Diseño de mezclas"),
    "models.taguchi": t("Diseño robusto de Taguchi"),
    "models.selection": t("Selección de variables"),
    "models.subsets": t("Todos los subconjuntos"),
    "models.simple": t("Regresión simple"),
    "models.polynomial": t("Regresión polinomial"),
    "models.nonlinear": t("Regresión no lineal"),
    "models.robust": t("Regresión robusta"),
    "models.poisson": t("Regresión de Poisson"),
    "models.probit": t("Regresión probit"),
    "models.general": t("Modelo lineal general"),
    "models.compare": t("Comparador de modelos"),
    "models.regression": t("Regresión lineal"),
    "models.logistic": t("Regresión logística"),
    "models.pca": t("Componentes principales"),
    "models.factors": t("Análisis factorial"),
    "models.discriminant": t("Análisis discriminante"),
    "models.correspondence": t("Correspondencias"),
    "models.canonical": t("Correlación canónica"),
    "models.pls": t("Mínimos cuadrados parciales"),
    "models.cluster": t("Clustering"),
    "models.decompose": t("Descomposición"),
    "models.forecast": t("Pronóstico"),
    "business.pivot": t("Tabla dinámica"),
    "business.chart": t("Gráfico"),
    "business.goal_seek": t("Buscar objetivo"),
    "business.sensitivity": t("Tabla de sensibilidad"),
    "models.garch": t("Volatilidad GARCH"),
    "models.smoothing": t("Medias móviles"),
    "models.regression_tests": t("Contrastes de la regresión"),
    "models.granger": t("Causalidad de Granger"),
    "models.cointegration": t("Cointegración"),
    "models.var": t("Modelo VAR"),
    "risk.monte_carlo": t("Simulación de Monte Carlo"),
    "optim.linear": t("Modelo lineal y entero"),
    "optim.scenarios": t("Escenarios"),
    "optim.portfolio": t("Cartera de Markowitz"),
  };
});
/** Results that hold a model the comparison understands. */
export const COMPARABLE = ["models.anova", "models.regression", "models.selection", "models.simple", "models.polynomial", "models.nonlinear", "models.general", "models.surface", "models.mixture"];
/** Analyses whose results can be written in the table with `F9`. */
export const SAVES_COLUMNS = ["stats.reliability", "models.regression", "models.logistic", "models.anova", "quality.cox", "quality.life_regression"];
export const NEEDS_DATA = (kind: string) => ["stats", "models", "business", "quality"].includes(kind.split(".")[0]) && !["quality.acceptance", "stats.distribution", "stats.proportions", "stats.power", "stats.precision", "models.compare", "business.goal_seek", "business.sensitivity"].includes(kind);
