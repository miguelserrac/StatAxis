import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";
import { language, setLanguage, t } from "./i18n.ts";
import { asError, call } from "./api";
import { megabytes } from "./format";
import { KIND_LABEL, METHODS, moduleOf, NEEDS_DATA, original, type ModuleId } from "./methods";
import { businessDefaults, GOAL, isWhatIf, SENSITIVITY } from "./business";
import type {
  Catalog, Chart, ChartStyle, DatasetInfo, DataSource, EngineEvent, ImageInfo, Json, Layout, McpCall, McpStatus, Memory, Project, ResultRecord, ResultSummary, RiskModel, Recoverable, Settings, TableEdit, TransformStep,
} from "./types";

export type Tab = "modelo" | "resumen" | "diagnosticos" | "tablas" | "validacion";
export type DrawerTab = "datos" | "receta" | "mcp" | "log";
export type Dialog = null | "import" | "samples" | "join" | "settings" | "palette" | "save_model" | "shortcuts" | "recovery" | "derive" | "sort" | "filter" | "find" | "dedupe" | "reshape" | "save_columns" | "design" | "random";
export interface Toast {
  id: number;
  tone: "info" | "ok" | "error";
  text: string;
  hint?: string | null;
  action?: { label: string; run: () => void };
}
export interface LogLine {
  level: string;
  message: string;
  at: number;
}
interface Job {
  id: string;
  kind: string;
  fraction: number;
  message: string;
}

interface State {
  ready: boolean;
  failure: string | null;
  catalog: Catalog;
  settings: Settings;
  mcp: McpStatus;
  memory: Memory;
  datasets: DatasetInfo[];
  active: string | null;
  column: string | null;
  /** Uncertain input selected in the risk model. */
  input: number | null;
  results: ResultSummary[];
  records: Record<string, ResultRecord>;
  project: Project;
  path: string | null;
  dirty: boolean;
  module: ModuleId;
  kind: Partial<Record<ModuleId, string>>;
  current: Record<string, string | null>;
  drafts: Record<string, Json>;
  /** Condition over the rows of each analysis. */
  filters: Record<string, string>;
  tab: Tab;
  /** Results that the next run must not replace. */
  kept: string[];
  job: Job | null;
  activity: McpCall[];
  log: LogLine[];
  toasts: Toast[];
  explorer: boolean;
  inspector: boolean;
  ribbon: boolean;
  drawer: boolean;
  drawerTab: DrawerTab;
  dialog: Dialog;
  /** Shows the report as it will be printed. */
  preview: boolean;
  /** Grows with each chart edited by hand. */
  restyled: number;
  /** Calculated column whose formula is being changed. */
  target: string | null;
  /** First way of creating a column that its dialog shows. */
  way: "formula" | "transform" | "recode" | "split" | "combine";
  /** Cell that the table must show. */
  jump: { id: string; row: number; column: number } | null;
  /** Work that another session did not get to save. */
  recoverable: Recoverable[];
}

/** An empty name stands for a project that has not been saved yet. */
const emptyLayout: Layout = { cover: false, subtitle: "", authors: "", date: "", logos: [], header: "", page_numbers: true, provenance: true, datasets: true };
const emptyProject: Project = { name: "", seed: 0, models: [], report: [], layout: emptyLayout, notes: "" };

export const useStore = create<State>(() => ({
  ready: false,
  failure: null,
  catalog: { version: "", samples: [], optimization_templates: [], risk_template: { inputs: [], equations: [], outputs: [], iterations: 10000, sampling: "latin_hypercube" }, functions: [], formulas: [] },
  settings: { theme: "light", lang: "es", threads: 4, memory_mb: 512, mcp_enabled: true, mcp_port: 47831, mcp_token: "", mcp_folders: [], auto_focus: true, recent: [] },
  mcp: { running: false, port: 47831, error: null, bridge: "" },
  memory: { cache: 0, budget: 0, process: 0, loaded: 0 },
  datasets: [],
  active: null,
  column: null,
  input: null,
  results: [],
  records: {},
  project: emptyProject,
  path: null,
  dirty: false,
  module: "inicio",
  kind: { estadistica: "stats.describe", experimentos: "models.anova", calidad: "quality.control", modelos: "models.regression", negocio: "business.pivot", riesgo: "risk.monte_carlo", solver: "optim.linear" },
  current: {},
  drafts: {},
  filters: {},
  tab: "resumen",
  kept: [],
  job: null,
  activity: [],
  log: [],
  toasts: [],
  explorer: true,
  inspector: true,
  ribbon: true,
  drawer: false,
  drawerTab: "datos",
  dialog: null,
  preview: false,
  restyled: 0,
  target: null,
  way: "formula",
  jump: null,
  recoverable: [],
}));

const set = useStore.setState;
const get = useStore.getState;

let counter = 0;
export const newId = (prefix: string) => `${prefix}_${Date.now().toString(36)}${(counter++).toString(36)}`;

// ---------------------------------------------------------------- messages

export function toast(t: Omit<Toast, "id">) {
  const id = ++counter;
  set((s) => ({ toasts: [...s.toasts.slice(-3), { ...t, id }] }));
  setTimeout(() => dismiss(id), t.tone === "error" ? 9000 : 5000);
}
export const dismiss = (id: number) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
export function report(e: unknown) {
  const { message, hint, code } = asError(e);
  toast({ tone: code === "cancelled" ? "info" : "error", text: message, hint });
}
/** Runs an action and shows its error, if any. */
export async function attempt<T>(f: () => Promise<T>): Promise<T | undefined> {
  try {
    return await f();
  } catch (e) {
    report(e);
    return undefined;
  }
}

// --------------------------------------------------------------- selection

export const activeDataset = (s: State) => s.datasets.find((d) => d.id === s.active) ?? null;
export const kindOf = (s: State) => s.kind[s.module] ?? null;
export const currentRecord = (s: State) => {
  const k = s.kind[s.module];
  const id = k ? s.current[k] : null;
  return id ? (s.records[id] ?? null) : null;
};

export function goTo(module: ModuleId) {
  const s = get();
  const kind = s.kind[module];
  set({ module, tab: module === "riesgo" || isWhatIf(kind ?? "") || (module === "solver" && kind !== "optim.portfolio") ? (kind && s.current[kind] ? "resumen" : "modelo") : "resumen" });
  if (kind) draft(kind);
}

/** Current parameters of an analysis, created from the dataset when missing. */
export function draft(kind: string): Json {
  const s = get();
  const existing = s.drafts[kind];
  if (existing) return existing;
  const d = activeDataset(s);
  let value: Json;
  if (METHODS[kind]) value = METHODS[kind].defaults(original(d));
  else if (kind.startsWith("business.")) value = businessDefaults(kind, original(d), s.drafts);
  else if (kind === "risk.monte_carlo") value = emptyRisk();
  else if (kind === "optim.scenarios") value = { scenarios: [], simulation: null };
  else value = emptyLinear();
  set((s) => ({ drafts: { ...s.drafts, [kind]: value } }));
  return value;
}
export const emptyRisk = (): RiskModel => ({ inputs: [], equations: [], outputs: [], correlations: null, iterations: 10000, sampling: "latin_hypercube" });
export const emptyLinear = (): Json => ({ sense: "maximize", objective: "", variables: [], constraints: [], parameters: {}, table: null, time_limit: 30, mip_gap: 0, relax: false });

export function patch(kind: string, changes: Json) {
  const base = draft(kind);
  set((s) => ({ drafts: { ...s.drafts, [kind]: { ...(s.drafts[kind] ?? base), ...changes } } }));
}
export const replaceDraft = (kind: string, value: Json) => set((s) => ({ drafts: { ...s.drafts, [kind]: value } }));

export function choose(kind: string, preset?: Json) {
  const module = moduleOf(kind);
  set((s) => ({ module, kind: { ...s.kind, [module]: kind } }));
  draft(kind);
  if (preset) {
    patch(kind, preset);
    const adapt = METHODS[kind].adapt;
    if (adapt) patch(kind, adapt(draft(kind), activeDataset(get())));
  }
  goTo(module);
}

export function selectDataset(id: string | null) {
  const s = get();
  if (id === s.active) return;
  // Parameters name columns, so they are rebuilt for the new dataset.
  const keep = Object.fromEntries(Object.entries(s.drafts).filter(([k]) => ["stats.distribution", "models.compare", "risk.monte_carlo", "optim.linear", "optim.scenarios", GOAL, SENSITIVITY].includes(k)));
  set({ active: id, column: null, drafts: keep, filters: {} });
  const kind = kindOf(get());
  if (kind) draft(kind);
}

// -------------------------------------------------------------- workspace

async function refresh() {
  const { datasets, results, memory } = await call<{ datasets: DatasetInfo[]; results: ResultSummary[]; memory: Memory }>("workspace");
  set({ datasets, results, memory });
  const s = get();
  if (!datasets.some((d) => d.id === s.active)) selectDataset(datasets[0]?.id ?? null);
}

async function reloadWorkspace(path: string | null) {
  const w = await call<{ datasets: DatasetInfo[]; results: ResultSummary[]; project: Project; memory: Memory }>("workspace");
  const records: Record<string, ResultRecord> = {};
  set({
    datasets: w.datasets, results: w.results, project: w.project, memory: w.memory, records, current: {}, drafts: {}, filters: {}, path, dirty: false,
    active: w.datasets[0]?.id ?? null, column: null,
  });
  const kind = kindOf(get());
  if (kind) draft(kind);
}

/** Every change of the project goes through here so that it reaches the engine. */
export function updateProject(changes: Partial<Project>) {
  set((s) => ({ project: { ...s.project, ...changes }, dirty: true }));
  return attempt(() => call("project_set", get().project));
}
export const updateLayout = (changes: Partial<Layout>) => updateProject({ layout: { ...get().project.layout, ...changes } });

/** Asks for pictures and stores them in the project. */
export async function pickImages(): Promise<ImageInfo[]> {
  const paths = await open({ multiple: true, title: t("Elegir imágenes"), filters: [{ name: t("Imágenes"), extensions: ["png", "jpg", "jpeg", "webp", "bmp", "gif"] }] });
  const added: ImageInfo[] = [];
  for (const path of paths ?? []) added.push(await call<ImageInfo>("image_add", { path }));
  return added;
}

/** Changes the look of a chart of a result, without computing it again. */
export async function styleChart(id: string, chart: string, style: ChartStyle) {
  const record = await call<ResultRecord>("chart_style", { id, chart, style });
  set((s) => ({ records: { ...s.records, [id]: record }, dirty: true, restyled: s.restyled + 1 }));
}

/** Pixels per point of the exported pictures: 2880 pixels wide. */
const PNG_SCALE = 4;
export async function copyChart(id: string, chart: Chart) {
  const image = call<{ data: string }>("chart_png", { id, chart: chart.id, scale: PNG_SCALE }).then(({ data }) => new Blob([Uint8Array.from(atob(data), (c) => c.charCodeAt(0))], { type: "image/png" }));
  await navigator.clipboard.write([new ClipboardItem({ "image/png": image })]);
  toast({ tone: "ok", text: t("Gráfico copiado como imagen.") });
}
export async function saveChart(id: string, chart: Chart) {
  let path = await save({ title: t("Guardar gráfico"), defaultPath: `${chart.style?.title ?? chart.title}.png`.replace(/[\\/:*?"<>|]/g, " "), filters: [{ name: "PNG", extensions: ["png"] }] });
  if (!path) return;
  if (!path.toLowerCase().endsWith(".png")) path += ".png";
  await call("chart_png", { id, chart: chart.id, scale: PNG_SCALE, path });
  toast({ tone: "ok", text: t("Exportado a {}.", fileName(path)) });
}

// ------------------------------------------------------------------ tables

let queue: Promise<unknown> = Promise.resolve();
/** Changes are sent one by one, in the order in which they were made. */
function change(f: () => Promise<DatasetInfo>): Promise<DatasetInfo> {
  const next = queue.then(f).then((d) => {
    set((s) => ({ datasets: s.datasets.map((x) => (x.id === d.id ? d : x)), dirty: true }));
    return d;
  });
  queue = next.catch(() => undefined);
  return next;
}
export const editTable = (id: string, edits: TableEdit[]) => change(() => call("table_edit", { id, edits }));
export const undoEdit = (id: string) => change(() => call("table_undo", { id }));
export const redoEdit = (id: string) => change(() => call("table_redo", { id }));
export const deriveColumn = (id: string, name: string, expression: string) => change(() => call("table_derive", { id, name, expression }));
export const saveColumns = async (result: string, columns: string[]) => {
  const d = await change(() => call("result_save_columns", { id: result, columns }));
  toast({ tone: "ok", text: t("Columnas guardadas en {}.", d.name), action: { label: t("Ver datos"), run: () => { selectDataset(d.id); goTo("datos"); } } });
};
export const freezeColumn = (id: string, column: string) => change(() => call("table_freeze", { id, column }));

/** Opens the dialog that creates a column or changes the formula of one. */
export const editColumn = (way: State["way"] = "formula", target: string | null = null) => set({ dialog: "derive", way, target });

/** Table with the runs of a designed experiment. */
export async function createDesign(spec: Json, name: string) {
  const d = await call<DatasetInfo>("design_create", { spec, name: name || null });
  await refresh();
  selectDataset(d.id);
  set({ dirty: true, module: "datos" });
}
export const randomColumn = (id: string, name: string, distribution: Json, seed: number) => change(() => call("table_random", { id, name, distribution, seed }));

/** Creates another table from this one. */
export async function reshapeTable(id: string, how: Json) {
  const d = await call<DatasetInfo>("table_reshape", { id, how });
  await refresh();
  selectDataset(d.id);
  set({ dirty: true, module: "datos" });
}

export async function exportTable(d: DatasetInfo) {
  let path = await save({ title: t("Exportar datos"), defaultPath: `${d.name}.xlsx`.replace(/[\\/:*?"<>|]/g, " "), filters: [{ name: t("Libro de Excel"), extensions: ["xlsx"] }, { name: "CSV", extensions: ["csv"] }] });
  if (!path) return;
  const csv = path.toLowerCase().endsWith(".csv");
  if (!csv && !path.toLowerCase().endsWith(".xlsx")) path += ".xlsx";
  await call("table_export", { id: d.id, path, xlsx: !csv });
  toast({ tone: "ok", text: t("Exportado a {}.", fileName(path)) });
}

/** Returns the rows and columns of the block. */
export async function pasteCells(id: string, row: number, column: number, text: string): Promise<[number, number]> {
  let size: [number, number] = [0, 0];
  await change(async () => {
    const r = await call<{ dataset: DatasetInfo; size: [number, number] }>("table_paste", { id, row, column, text });
    // The names of the columns do not take up a row.
    size = [Math.min(r.size[0], r.dataset.rows - row), r.size[1]];
    return r.dataset;
  });
  return size;
}

interface Range {
  row: number;
  column: number;
  rows: number;
  columns: number;
}
export async function copyCells(id: string, range: Range, header = false) {
  await navigator.clipboard.writeText(await call<string>("table_copy", { id, ...range, header }));
}
export async function cutCells(id: string, range: Range) {
  await copyCells(id, range);
  await editTable(id, [{ op: "clear", ...range }]);
}

export async function newTable() {
  const d = await call<DatasetInfo>("table_create", {});
  await refresh();
  selectDataset(d.id);
  set({ dirty: true, module: "datos" });
}

export async function loadDataset(source: DataSource, name?: string) {
  const d = await call<DatasetInfo>("dataset_load", { source, name: name || null });
  await refresh();
  selectDataset(d.id);
  set({ dirty: true, module: "datos" });
  return d;
}

export async function setRecipe(id: string, recipe: TransformStep[]) {
  await call("dataset_recipe", { id, recipe });
  await refresh();
  set({ dirty: true });
}

export async function unloadDataset(id: string) {
  await call("dataset_unload", { id });
  await refresh();
  set({ dirty: true });
}

export async function releaseMemory() {
  const freed = await call<number>("memory_release");
  await refresh();
  toast({ tone: "ok", text: t("Caché liberada: {}.", megabytes(freed)), hint: t("Los datos se vuelven a leer del disco cuando hagan falta.") });
}

// ---------------------------------------------------------------- analyses

/** Parameters sent to the engine for the analysis on screen. */
function request(kind: string): Json {
  if (kind === "optim.scenarios") return { ...draft(kind), model: draft("optim.linear") };
  return draft(kind);
}

export async function run(kind = kindOf(get()), extra?: Json) {
  if (!kind || get().job) return;
  if (extra) patch(kind, extra);
  const s = get();
  const linked = kind === "optim.portfolio" || (["stats.proportions", "stats.power", "stats.precision"].includes(kind) && Boolean(draft(kind).column)) || Boolean(draft("optim.linear").table && kind.startsWith("optim."));
  const dataset = NEEDS_DATA(kind) || linked ? s.active : null;
  if (NEEDS_DATA(kind) && !dataset) {
    toast({ tone: "error", text: t("Carga un conjunto de datos antes de ejecutar."), action: { label: t("Importar datos"), run: () => set({ dialog: "import" }) } });
    return;
  }
  const id = newId("job");
  set({ job: { id, kind, fraction: 0, message: t("Calculando") } });
  try {
    const record = await call<ResultRecord>("run", { kind, params: request(kind), dataset_id: dataset, filter: dataset ? s.filters[kind]?.trim() || null : null, job_id: id, replace: s.kept.includes(s.current[kind] ?? "") ? null : (s.current[kind] ?? null) });
    show(record);
  } catch (e) {
    report(e);
  } finally {
    set({ job: null });
    void attempt(refreshResults);
  }
}
export const cancelRun = () => {
  const j = get().job;
  if (j) void attempt(() => call("cancel", { id: j.id }));
};

/** Computes again, with the current data, the results that are out of date. */
export async function recalculate(ids: string[]) {
  if (get().job) return;
  let cancelled = false;
  for (const id of ids) {
    const r = get().results.find((x) => x.id === id);
    if (!r || cancelled) continue;
    const job = newId("job");
    set({ job: { id: job, kind: r.kind, fraction: 0, message: t("Calculando") } });
    try {
      const record = await call<ResultRecord>("rerun", { id, job_id: job });
      if (get().records[id]) remember(record);
      set({ dirty: true });
    } catch (e) {
      cancelled = asError(e).code === "cancelled";
      report(e);
    }
  }
  set({ job: null });
  await refreshResults();
}

const MAX_RECORDS = 25;
function remember(r: ResultRecord) {
  set((s) => {
    const rest = Object.entries(s.records).filter(([k]) => k !== r.id);
    const shown = new Set(Object.values(s.current));
    while (rest.length >= MAX_RECORDS) {
      const i = rest.findIndex(([k]) => !shown.has(k));
      if (i < 0) break;
      rest.splice(i, 1);
    }
    return { records: Object.fromEntries([...rest, [r.id, r]]) };
  });
}

function show(r: ResultRecord) {
  const module = moduleOf(r.kind);
  remember(r);
  set((s) => ({
    module,
    kind: { ...s.kind, [module]: r.kind },
    current: { ...s.current, [r.kind]: r.id },
    tab: s.module === module && s.kind[module] === r.kind && s.tab !== "modelo" ? s.tab : "resumen",
  }));
}

/** Opens a stored result together with the parameters that produced it. */
export async function openResult(id: string) {
  const r = get().records[id] ?? (await call<ResultRecord>("result", { id }));
  if (r.dataset_id && get().datasets.some((d) => d.id === r.dataset_id)) selectDataset(r.dataset_id);
  if (r.kind === "optim.scenarios") {
    const { model, ...rest } = r.params;
    set((s) => ({ drafts: { ...s.drafts, "optim.linear": { ...emptyLinear(), ...model }, "optim.scenarios": { scenarios: [], simulation: null, ...rest } } }));
  } else {
    const base = METHODS[r.kind]?.defaults(original(activeDataset(get()))) ?? (r.kind.startsWith("business.") ? businessDefaults(r.kind, activeDataset(get()), {}) : r.kind === "optim.linear" ? emptyLinear() : r.kind === "risk.monte_carlo" ? emptyRisk() : {});
    set((s) => ({ drafts: { ...s.drafts, [r.kind]: { ...base, ...r.params } } }));
  }
  set((s) => ({ tab: "resumen", filters: { ...s.filters, [r.kind]: r.filter ?? "" } }));
  show(r);
}

async function refreshResults() {
  const w = await call<{ results: ResultSummary[] }>("workspace");
  set({ results: w.results });
}

export async function removeResult(id: string) {
  await call("result_remove", { id });
  set((s) => ({
    results: s.results.filter((r) => r.id !== id),
    current: Object.fromEntries(Object.entries(s.current).map(([k, v]) => [k, v === id ? null : v])),
  }));
}

export function pin(id: string) {
  const { project } = get();
  if (project.report.some((b) => b.type === "result" && b.result_id === id)) {
    updateProject({ report: project.report.filter((b) => !(b.type === "result" && b.result_id === id)) });
    toast({ tone: "info", text: t("Quitado del informe.") });
    return;
  }
  updateProject({ report: [...project.report, { type: "result", id: newId("b"), result_id: id, comment: "", parts: {} }] });
  toast({ tone: "ok", text: t("Añadido al informe."), action: { label: t("Ver informe"), run: () => goTo("informes") } });
}

/** Marks a result so that the next run adds another one, or removes the mark. */
export const keep = (id: string) => set((s) => ({ kept: s.kept.includes(id) ? s.kept.filter((k) => k !== id) : [...s.kept, id] }));

export function saveModel(name: string) {
  const s = get();
  const kind = kindOf(s);
  if (!kind) return;
  updateProject({ models: [...s.project.models, { id: newId("m"), name: name.trim() || KIND_LABEL[kind], kind, params: structuredClone(request(kind)), ...(s.filters[kind]?.trim() ? { filter: s.filters[kind] } : {}) }] });
  toast({ tone: "ok", text: t("Análisis guardado en el proyecto.") });
}
export function openModel(id: string) {
  const m = get().project.models.find((m) => m.id === id);
  if (!m) return;
  if (m.kind === "optim.scenarios") {
    const { model, ...rest } = structuredClone(m.params);
    replaceDraft("optim.linear", model);
    replaceDraft(m.kind, rest);
  } else replaceDraft(m.kind, structuredClone(m.params));
  set((s) => ({ filters: { ...s.filters, [m.kind]: m.filter ?? "" } }));
  choose(m.kind);
}

// ----------------------------------------------------------------- project

const projectFilter = () => [{ name: t("Proyecto de StatAxis"), extensions: ["stataxis"] }];
export const projectName = (p: Project) => p.name || t("Proyecto sin título");
const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;

async function remember_path(path: string) {
  const s = get().settings;
  await applySettings({ ...s, recent: [path, ...s.recent.filter((r) => r !== path)].slice(0, 8) });
}

export async function saveProject(as = false): Promise<boolean> {
  const s = get();
  let path = as ? null : s.path;
  if (!path) path = await save({ title: t("Guardar proyecto"), defaultPath: `${projectName(s.project)}.stataxis`, filters: projectFilter() });
  if (!path) return false;
  if (!path.toLowerCase().endsWith(".stataxis")) path += ".stataxis";
  const name = fileName(path).replace(/\.stataxis$/i, "");
  if (!s.project.name) {
    set((s) => ({ project: { ...s.project, name } }));
    await call("project_set", get().project);
  }
  await call("project_save", { path });
  set({ path, dirty: false });
  await remember_path(path);
  toast({ tone: "ok", text: t("Proyecto guardado en {}.", fileName(path)) });
  return true;
}

/** Asks before losing changes. Returns false when the user keeps working. */
async function mayDiscard(): Promise<boolean> {
  return !get().dirty || ask(t("Hay cambios sin guardar. ¿Quieres descartarlos?"), { title: "StatAxis", kind: "warning", okLabel: t("Descartar"), cancelLabel: t("Seguir editando") });
}

export async function openProject(path?: string) {
  if (!(await mayDiscard())) return;
  const target = path ?? (await open({ title: t("Abrir proyecto"), multiple: false, filters: projectFilter() }));
  if (typeof target !== "string") return;
  await call("project_open", { path: target });
  await call("autosave_forget");
  await reloadWorkspace(target);
  await remember_path(target);
  set({ module: get().datasets.length ? "datos" : "inicio" });
}

export async function newProject() {
  if (!(await mayDiscard())) return;
  await call("project_new");
  await call("autosave_forget");
  await call("table_create", {});
  await reloadWorkspace(null);
  set({ module: "datos" });
}

const AUTOSAVE_MS = 8_000;
let unsaved = false;
/** A copy of the work is kept while there are changes, in case of a failure. */
function watchChanges() {
  useStore.subscribe((s, before) => {
    if (s.dirty && (s.datasets !== before.datasets || s.project !== before.project || !before.dirty)) unsaved = true;
    if (!s.dirty) unsaved = false;
  });
  setInterval(() => {
    if (!unsaved) return;
    unsaved = false;
    call("autosave", { path: get().path }).catch((e) => set((s) => ({ log: [...s.log.slice(-499), { level: "warn", message: asError(e).message, at: Date.now() }] })));
  }, AUTOSAVE_MS);
}

export async function recoverWork(r: Recoverable) {
  await call("recovery_open", { id: r.id });
  await reloadWorkspace(r.path);
  set((s) => ({ dirty: true, dialog: null, recoverable: s.recoverable.filter((x) => x.id !== r.id), module: s.datasets.length ? "datos" : "inicio" }));
}
export async function discardWork(r: Recoverable) {
  await call("recovery_discard", { id: r.id });
  set((s) => {
    const recoverable = s.recoverable.filter((x) => x.id !== r.id);
    return { recoverable, dialog: recoverable.length ? s.dialog : null };
  });
}

export type ReportFormat = "docx" | "html" | "markdown" | "json" | "xlsx";
const formats = (): Record<ReportFormat, [string, string]> => ({ docx: [t("Documento de Word"), "docx"], html: [t("Página HTML"), "html"], markdown: ["Markdown", "md"], json: [t("JSON reproducible"), "json"], xlsx: [t("Libro de Excel"), "xlsx"] });

/** Exports the report, or one result when its identifier is given. */
export async function exportReport(format: ReportFormat, result?: ResultRecord) {
  const [name, extension] = formats()[format];
  let path = await save({ title: t("Exportar"), defaultPath: `${result?.title ?? projectName(get().project)}.${extension}`.replace(/[\\/:*?"<>|]/g, " "), filters: [{ name, extensions: [extension] }] });
  if (!path) return;
  if (!path.toLowerCase().endsWith(`.${extension}`)) path += `.${extension}`;
  await call("report_export", { path, format, results: result ? [result.id] : [] });
  toast({ tone: "ok", text: t("Exportado a {}.", fileName(path)) });
}

/** Prints through the system dialog, which also saves as PDF. */
export async function printReport() {
  const html = await call<string>("report_html");
  document.getElementById("print-frame")?.remove();
  const frame = document.createElement("iframe");
  frame.id = "print-frame";
  frame.style.cssText = "position:fixed;right:0;bottom:0;width:0;height:0;border:0";
  frame.srcdoc = html;
  frame.onload = () => {
    frame.contentWindow?.focus();
    frame.contentWindow?.print();
  };
  document.body.appendChild(frame);
}

// ---------------------------------------------------------------- settings

export async function applySettings(settings: Settings) {
  const mcp = await invoke<McpStatus>("settings_set", { settings });
  document.documentElement.dataset.theme = settings.theme;
  const translated = settings.lang !== language();
  setLanguage(settings.lang);
  set({ settings, mcp });
  if (translated) await translate();
  return mcp;
}

/** Texts written by the engine are read again in the new language; nothing is recomputed. */
async function translate() {
  const shown = Object.values(get().current).filter((id): id is string => Boolean(id));
  const [catalog, w, ...records] = await Promise.all([
    call<Catalog>("catalog"),
    call<{ datasets: DatasetInfo[]; results: ResultSummary[] }>("workspace"),
    ...shown.map((id) => call<ResultRecord>("result", { id }).catch(() => null)),
  ]);
  set({ catalog, datasets: w.datasets, results: w.results, records: Object.fromEntries(records.flatMap((r) => (r ? [[r.id, r]] : []))), toasts: [] });
}

// ----------------------------------------------------------------- startup

function onEngineEvent(e: EngineEvent) {
  switch (e.type) {
    case "progress":
      set((s) => (s.job?.id === e.job_id ? { job: { ...s.job, fraction: e.fraction, message: e.message } } : {}));
      break;
    case "log":
      set((s) => ({ log: [...s.log.slice(-499), { level: e.level, message: e.message, at: e.at }] }));
      break;
    case "datasets_changed":
      void attempt(refresh);
      break;
    case "focus_result":
      void attempt(() => openResult(e.result_id));
      break;
    case "result_added":
      if (e.origin === "mcp") {
        void attempt(refreshResults);
        if (get().settings.auto_focus) void attempt(() => openResult(e.result_id));
        else toast({ tone: "info", text: t("Cliente MCP: {}", e.title), action: { label: t("Abrir"), run: () => void attempt(() => openResult(e.result_id)) } });
      }
      break;
    case "project_changed":
      break;
  }
}

let started = false;
export async function start() {
  if (started) return;
  started = true;
  try {
    await listen<EngineEvent>("engine:event", (e) => onEngineEvent(e.payload));
    await listen<McpCall>("mcp:event", ({ payload }) => {
      const edits = payload.ok && ["dataset_load", "dataset_transform", "dataset_join", "dataset_unload", "table_create", "table_edit"].includes(payload.tool);
      set((s) => ({ activity: [...s.activity.slice(-299), payload], dirty: s.dirty || edits }));
      if (!payload.result_id || !payload.ok) toast({ tone: payload.ok ? "info" : "error", text: `MCP · ${payload.tool}`, hint: payload.message });
    });
    const [settings, mcp, catalog, file] = await Promise.all([
      invoke<Settings>("settings_get"),
      invoke<McpStatus>("mcp_status"),
      call<Catalog>("catalog"),
      invoke<string | null>("startup_file"),
    ]);
    document.documentElement.dataset.theme = settings.theme;
    setLanguage(settings.lang);
    set({ settings, mcp, catalog });
    await reloadWorkspace(null);
    set({ ready: true });
    if (file) await attempt(() => openProject(file));
    const recoverable = (await attempt(() => call<Recoverable[]>("recovery_list"))) ?? [];
    if (recoverable.length) set({ recoverable, dialog: "recovery" });
    watchChanges();
    if (settings.mcp_enabled && !mcp.running) toast({ tone: "error", text: t("El servidor MCP no pudo abrir el puerto {}.", mcp.port), hint: t("Cambia el puerto en Ajustes.") });
    await getCurrentWindow().onCloseRequested(async (e) => {
      if (!(await mayDiscard())) e.preventDefault();
      else await call("autosave_forget").catch(() => undefined);
    });
    await getCurrentWindow().onDragDropEvent((e) => {
      if (e.payload.type === "drop" && e.payload.paths[0]) dropped(e.payload.paths[0]);
    });
    setInterval(() => void call<Memory>("memory").then((memory) => set({ memory })).catch(() => undefined), 5000);
  } catch (e) {
    set({ failure: asError(e).message });
  }
}

export let droppedFile: string | null = null;
export const takeDropped = () => {
  const f = droppedFile;
  droppedFile = null;
  return f;
};
function dropped(path: string) {
  if (path.toLowerCase().endsWith(".stataxis")) void attempt(() => openProject(path));
  else {
    droppedFile = path;
    set({ dialog: "import" });
  }
}
