import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";
import { asError, call } from "./api";
import { megabytes } from "./format";
import { KIND_LABEL, METHODS, moduleOf, NEEDS_DATA, type ModuleId } from "./methods";
import type {
  Catalog, DatasetInfo, DataSource, EngineEvent, Json, McpCall, McpStatus, Memory, Project, ResultRecord, ResultSummary, RiskModel, Settings, TransformStep,
} from "./types";

export type Tab = "modelo" | "resumen" | "diagnosticos" | "tablas" | "validacion";
export type DrawerTab = "datos" | "receta" | "mcp" | "log";
export type Dialog = null | "import" | "samples" | "join" | "settings" | "palette" | "save_model";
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
  tab: Tab;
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
}

const emptyProject: Project = { name: "Proyecto sin título", seed: 0, models: [], report: [], notes: "" };

export const useStore = create<State>(() => ({
  ready: false,
  failure: null,
  catalog: { version: "", samples: [], optimization_templates: [], risk_template: { inputs: [], equations: [], outputs: [], iterations: 10000, sampling: "latin_hypercube" }, functions: [] },
  settings: { theme: "light", threads: 4, memory_mb: 512, mcp_enabled: true, mcp_port: 47831, mcp_token: "", mcp_folders: [], auto_focus: true, recent: [] },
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
  kind: { estadistica: "stats.describe", modelos: "models.regression", riesgo: "risk.monte_carlo", solver: "optim.linear" },
  current: {},
  drafts: {},
  tab: "resumen",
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
  set({ module, tab: module === "riesgo" || (module === "solver" && kind !== "optim.portfolio") ? (kind && s.current[kind] ? "resumen" : "modelo") : "resumen" });
  if (kind) draft(kind);
}

/** Current parameters of an analysis, created from the dataset when missing. */
export function draft(kind: string): Json {
  const s = get();
  const existing = s.drafts[kind];
  if (existing) return existing;
  const d = activeDataset(s);
  let value: Json;
  if (METHODS[kind]) value = METHODS[kind].defaults(d);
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
  if (preset) patch(kind, preset);
  goTo(module);
}

export function selectDataset(id: string | null) {
  const s = get();
  if (id === s.active) return;
  // Parameters name columns, so they are rebuilt for the new dataset.
  const keep = Object.fromEntries(Object.entries(s.drafts).filter(([k]) => ["risk.monte_carlo", "optim.linear", "optim.scenarios"].includes(k)));
  set({ active: id, column: null, drafts: keep });
  const kind = kindOf(get());
  if (kind) draft(kind);
}

// -------------------------------------------------------------- workspace

async function refresh() {
  const [datasets, memory] = await Promise.all([call<DatasetInfo[]>("datasets"), call<Memory>("memory")]);
  set({ datasets, memory });
  const s = get();
  if (!datasets.some((d) => d.id === s.active)) selectDataset(datasets[0]?.id ?? null);
}

async function reloadWorkspace(path: string | null) {
  const w = await call<{ datasets: DatasetInfo[]; results: ResultSummary[]; project: Project; memory: Memory }>("workspace");
  const records: Record<string, ResultRecord> = {};
  set({
    datasets: w.datasets, results: w.results, project: w.project, memory: w.memory, records, current: {}, drafts: {}, path, dirty: false,
    active: w.datasets[0]?.id ?? null, column: null,
  });
  const kind = kindOf(get());
  if (kind) draft(kind);
}

/** Every change of the project goes through here so that it reaches the engine. */
export function updateProject(changes: Partial<Project>) {
  set((s) => ({ project: { ...s.project, ...changes }, dirty: true }));
  void attempt(() => call("project_set", get().project));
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
  toast({ tone: "ok", text: `Caché liberada: ${megabytes(freed)}.`, hint: "Los datos se vuelven a leer del disco cuando hagan falta." });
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
  const linked = kind === "optim.portfolio" || Boolean(draft("optim.linear").table && kind.startsWith("optim."));
  const dataset = NEEDS_DATA(kind) || linked ? s.active : null;
  if (NEEDS_DATA(kind) && !dataset) {
    toast({ tone: "error", text: "Carga un conjunto de datos antes de ejecutar.", action: { label: "Importar datos", run: () => set({ dialog: "import" }) } });
    return;
  }
  const id = newId("job");
  set({ job: { id, kind, fraction: 0, message: "Calculando" } });
  try {
    const record = await call<ResultRecord>("run", { kind, params: request(kind), dataset_id: dataset, job_id: id, replace: s.current[kind] ?? null });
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
    const base = METHODS[r.kind]?.defaults(activeDataset(get())) ?? (r.kind === "optim.linear" ? emptyLinear() : r.kind === "risk.monte_carlo" ? emptyRisk() : {});
    set((s) => ({ drafts: { ...s.drafts, [r.kind]: { ...base, ...r.params } } }));
  }
  set({ tab: "resumen" });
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
    toast({ tone: "info", text: "Quitado del informe." });
    return;
  }
  updateProject({ report: [...project.report, { type: "result", id: newId("b"), result_id: id, comment: "" }] });
  toast({ tone: "ok", text: "Añadido al informe.", action: { label: "Ver informe", run: () => goTo("informes") } });
}

export function saveModel(name: string) {
  const s = get();
  const kind = kindOf(s);
  if (!kind) return;
  updateProject({ models: [...s.project.models, { id: newId("m"), name: name.trim() || KIND_LABEL[kind], kind, params: structuredClone(request(kind)) }] });
  toast({ tone: "ok", text: "Análisis guardado en el proyecto." });
}
export function openModel(id: string) {
  const m = get().project.models.find((m) => m.id === id);
  if (!m) return;
  if (m.kind === "optim.scenarios") {
    const { model, ...rest } = structuredClone(m.params);
    replaceDraft("optim.linear", model);
    replaceDraft(m.kind, rest);
  } else replaceDraft(m.kind, structuredClone(m.params));
  choose(m.kind);
}

// ----------------------------------------------------------------- project

const PROJECT_FILTER = [{ name: "Proyecto de StatAxis", extensions: ["stataxis"] }];
const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;

async function remember_path(path: string) {
  const s = get().settings;
  await applySettings({ ...s, recent: [path, ...s.recent.filter((r) => r !== path)].slice(0, 8) });
}

export async function saveProject(as = false): Promise<boolean> {
  const s = get();
  let path = as ? null : s.path;
  if (!path) path = await save({ title: "Guardar proyecto", defaultPath: `${s.project.name}.stataxis`, filters: PROJECT_FILTER });
  if (!path) return false;
  if (!path.toLowerCase().endsWith(".stataxis")) path += ".stataxis";
  const name = fileName(path).replace(/\.stataxis$/i, "");
  if (s.project.name === emptyProject.name) {
    set((s) => ({ project: { ...s.project, name } }));
    await call("project_set", get().project);
  }
  await call("project_save", { path });
  set({ path, dirty: false });
  await remember_path(path);
  toast({ tone: "ok", text: `Proyecto guardado en ${fileName(path)}.` });
  return true;
}

/** Asks before losing changes. Returns false when the user keeps working. */
async function mayDiscard(): Promise<boolean> {
  return !get().dirty || ask("Hay cambios sin guardar. ¿Quieres descartarlos?", { title: "StatAxis", kind: "warning", okLabel: "Descartar", cancelLabel: "Seguir editando" });
}

export async function openProject(path?: string) {
  if (!(await mayDiscard())) return;
  const target = path ?? (await open({ title: "Abrir proyecto", multiple: false, filters: PROJECT_FILTER }));
  if (typeof target !== "string") return;
  await call("project_open", { path: target });
  await reloadWorkspace(target);
  await remember_path(target);
  set({ module: get().datasets.length ? "datos" : "inicio" });
}

export async function newProject() {
  if (!(await mayDiscard())) return;
  await call("project_new");
  await reloadWorkspace(null);
  set({ module: "inicio" });
}

export type ReportFormat = "html" | "markdown" | "json" | "xlsx";
const FORMATS: Record<ReportFormat, [string, string]> = { html: ["Página HTML", "html"], markdown: ["Markdown", "md"], json: ["JSON reproducible", "json"], xlsx: ["Libro de Excel", "xlsx"] };

/** Exports the report, or one result when its identifier is given. */
export async function exportReport(format: ReportFormat, result?: ResultRecord) {
  const [name, extension] = FORMATS[format];
  let path = await save({ title: "Exportar", defaultPath: `${result?.title ?? get().project.name}.${extension}`.replace(/[\\/:*?"<>|]/g, " "), filters: [{ name, extensions: [extension] }] });
  if (!path) return;
  if (!path.toLowerCase().endsWith(`.${extension}`)) path += `.${extension}`;
  await call("report_export", { path, format, results: result ? [result.id] : [] });
  toast({ tone: "ok", text: `Exportado a ${fileName(path)}.` });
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
  set({ settings, mcp });
  return mcp;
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
        else toast({ tone: "info", text: `Cliente MCP: ${e.title}`, action: { label: "Abrir", run: () => void attempt(() => openResult(e.result_id)) } });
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
      const edits = payload.ok && ["dataset_load", "dataset_transform", "dataset_join", "dataset_unload"].includes(payload.tool);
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
    set({ settings, mcp, catalog });
    await reloadWorkspace(null);
    set({ ready: true });
    if (file) await attempt(() => openProject(file));
    if (settings.mcp_enabled && !mcp.running) toast({ tone: "error", text: `El servidor MCP no pudo abrir el puerto ${mcp.port}.`, hint: "Cambia el puerto en Ajustes." });
    await getCurrentWindow().onCloseRequested(async (e) => {
      if (!(await mayDiscard())) e.preventDefault();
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
