import { columnsOf } from "./methods.ts";
import type { DatasetInfo, Json } from "./types";

/** Starting parameters of the business tools, which have forms of their own. */
export const PIVOT = "business.pivot";
export const CHART = "business.chart";
export const GOAL = "business.goal_seek";
export const SENSITIVITY = "business.sensitivity";
export const isWhatIf = (kind: string) => kind === GOAL || kind === SENSITIVITY;

export interface GroupField { column: string; group: string; width: number | null }
export interface Entry { name: string; value: number }
export interface Equation { name: string; expression: string }

export const kindOfColumn = (d: DatasetInfo | null, name: string) => d?.columns.find((c) => c.name === name)?.kind ?? "text";
export const isNumber = (kind: string) => kind === "number" || kind === "integer";
/** Texts and dates can only be counted. */
export const statFor = (d: DatasetInfo | null, column: string, stat: string) => (isNumber(kindOfColumn(d, column)) || stat === "count" || stat === "unique" ? stat : "count");
/** Grouping that suits a column when it is added: dates by month. */
export const fieldOf = (d: DatasetInfo | null, column: string): GroupField => ({ column, group: kindOfColumn(d, column) === "date" ? "month" : "none", width: null });

function pivotDefaults(d: DatasetInfo | null): Json {
  const texts = columnsOf(d, "text"), numbers = columnsOf(d, "number"), dates = columnsOf(d, "date").filter((c) => !numbers.includes(c));
  const row = texts[0] ?? dates[0] ?? numbers[0];
  const value = (d?.columns.filter((c) => c.kind === "number").at(-1) ?? d?.columns.find((c) => c.kind === "integer"))?.name ?? row;
  return { rows: row ? [fieldOf(d, row)] : [], columns: [], values: value ? [{ column: value, stat: statFor(d, value, "sum"), show: "value" }] : [], filters: [], subtotals: true, totals: true, order: "label" };
}
function chartDefaults(d: DatasetInfo | null): Json {
  const p = pivotDefaults(d);
  return { kind: "bar", x: p.rows[0] ?? null, y: p.values.map((v: Json) => ({ column: v.column, stat: v.stat, secondary: false, line: false })), group: null, size: null, label: null, stacked: false, horizontal: false, trend: false, bins: null, order: "label", filters: [], title: null };
}

/** From 20 % below to 20 % above the current value. */
export function sweepOf(e: Entry): Json {
  const ends = e.value ? [e.value * 0.8, e.value * 1.2] : [-1, 1];
  const round = (v: number) => Number(v.toPrecision(12));
  return { name: e.name, from: round(Math.min(...ends)), to: round(Math.max(...ends)), points: 9 };
}

/** Adds to a model the choices of each tool that it still lacks. */
export function complete(kind: string, m: Json): Json {
  const inputs = (m.inputs ?? []) as Entry[], equations = (m.equations ?? []) as Equation[];
  const last = equations[equations.length - 1]?.name ?? "";
  const exists = (n: string) => equations.some((e) => e.name === n), known = (n?: string) => inputs.some((i) => i.name === n);
  const model = { inputs, equations };
  if (kind === GOAL) return { ...model, output: exists(m.output) ? m.output : last, goal: m.goal ?? 0, change: known(m.change) ? m.change : (inputs[0]?.name ?? ""), min: m.min ?? null, max: m.max ?? null };
  const outputs = ((m.outputs ?? []) as string[]).filter(exists);
  return { ...model, outputs: outputs.length ? outputs : last ? [last] : [], row: known(m.row?.name) ? m.row : inputs[0] ? sweepOf(inputs[0]) : null, column: known(m.column?.name) ? m.column : null };
}

/** The two what-if tools share their model, so each one starts from the other. */
export function businessDefaults(kind: string, d: DatasetInfo | null, drafts: Record<string, Json>): Json {
  if (kind === PIVOT) return pivotDefaults(d);
  if (kind === CHART) return chartDefaults(d);
  const other = drafts[kind === GOAL ? SENSITIVITY : GOAL];
  return complete(kind, { inputs: other?.inputs, equations: other?.equations });
}
