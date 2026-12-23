import { ArrowRight, FileSearch, FolderPlus, Trash2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { locale, t, type Lang } from "../lib/i18n";
import { asError, call } from "../lib/api";
import { megabytes, num, plain as plainCell } from "../lib/format";
import { columnsOf, FAMILIES, KIND_LABEL, moduleOf, MODULES } from "../lib/methods";
import {
  activeDataset, applySettings, attempt, editColumn, exportTable, type Dialog, choose, discardWork, exportReport, goTo, kindOf, loadDataset, newProject, newTable, openModel, openProject, openResult, printReport, recoverWork, releaseMemory, run, saveModel, saveProject, selectDataset, takeDropped, useStore,
} from "../lib/store";
import type { Cell, DatasetInfo, DataSource, Json } from "../lib/types";
import { openTemplate } from "../modules/Solver";
import { Button, Check, cx, IconButton, Labeled, Modal, NumberInput, Select, TextInput } from "./ui";

const close = () => useStore.setState({ dialog: null });
const baseName = (p: string) => (p.split(/[\\/]/).pop() ?? p).replace(/\.[^.]+$/, "");

interface Inspection {
  type: "csv" | "parquet" | "excel" | "sqlite";
  size: number;
  delimiter?: string;
  encoding?: string;
  sheets?: string[];
  tables?: string[];
}
export function ImportDialog() {
  const [path, setPath] = useState("");
  const [info, setInfo] = useState<Inspection | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [name, setName] = useState("");
  const [o, setO] = useState<Json>({});
  const set = (c: Json) => setO({ ...o, ...c });
  const inspect = async (p: string) => {
    setError(null);
    setInfo(null);
    try {
      const i = await call<Inspection>("file_inspect", { path: p });
      setPath(p);
      setName(baseName(p));
      setInfo(i);
      setO({ delimiter: i.delimiter, has_header: true, sheet: i.sheets?.[0], range: "", table: i.tables?.[0] ?? "", mode: i.tables?.length ? "table" : "query", query: "SELECT * FROM " });
    } catch (e) {
      setError(asError(e).message);
    }
  };
  const browse = async () => {
    const p = await open({ title: t("Importar datos"), multiple: false, filters: [{ name: t("Datos"), extensions: ["csv", "tsv", "txt", "parquet", "xlsx", "xlsm", "xls", "xlsb", "ods", "db", "sqlite", "sqlite3"] }] });
    if (typeof p === "string") await inspect(p);
  };
  useEffect(() => {
    const p = takeDropped();
    if (p) void inspect(p);
    else void attempt(browse);
  }, []);
  const source = (): DataSource => {
    switch (info!.type) {
      case "csv":
        return { type: "csv", path, delimiter: o.delimiter || null, has_header: o.has_header };
      case "excel":
        return { type: "excel", path, sheet: o.sheet ?? null, range: o.range.trim() || null };
      case "sqlite":
        return { type: "sqlite", path, table: o.mode === "table" ? o.table : null, query: o.mode === "query" ? o.query : null };
      default:
        return { type: "parquet", path };
    }
  };
  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await loadDataset(source(), name.trim());
      close();
    } catch (e) {
      const x = asError(e);
      setError([x.message, x.hint].filter(Boolean).join(" "));
      setBusy(false);
    }
  };
  return (
    <Modal title={t("Importar datos")} onClose={close} footer={<><Button onClick={close}>{t("Cancelar")}</Button><Button variant="primary" disabled={!info || busy} onClick={() => void submit()}>{busy ? t("Importando…") : t("Importar")}</Button></>}>
      <div className="flex items-center gap-2">
        <Button icon={FileSearch} onClick={() => void attempt(browse)}>{t("Elegir archivo")}</Button>
        <span className="min-w-0 truncate text-ink-2" title={path}>
          {path || t("CSV, TSV, Parquet, Excel o SQLite. También puedes arrastrarlo a la ventana.")}
        </span>
      </div>
      {info && (
        <div className="mt-4 space-y-3">
          <Labeled label={t("Nombre en el proyecto")}>
            <TextInput live value={name} onChange={setName} />
          </Labeled>
          {info.type === "csv" && (
            <>
              <Labeled label={t("Separador")} help={t("Detectado automáticamente. Codificación: {}.", info.encoding ?? "UTF-8")}>
                <Select value={o.delimiter ?? ""} options={[[",", t("Coma (,)")], [";", t("Punto y coma (;)")], ["\t", t("Tabulador")], ["|", t("Barra (|)")], [" ", t("Espacio")]]} onChange={(delimiter) => set({ delimiter })} />
              </Labeled>
              <Check checked={o.has_header} onChange={(has_header) => set({ has_header })}>{t("La primera fila contiene los nombres")}</Check>
            </>
          )}
          {info.type === "excel" && (
            <div className="grid grid-cols-2 gap-3">
              <Labeled label={t("Hoja")}>
                <Select value={o.sheet ?? ""} options={(info.sheets ?? []).map((s) => [s, s])} onChange={(sheet) => set({ sheet })} />
              </Labeled>
              <Labeled label={t("Rango")} help={t("Vacío: toda la hoja.")}>
                <TextInput live mono placeholder="A1:F200" value={o.range} onChange={(range) => set({ range })} />
              </Labeled>
            </div>
          )}
          {info.type === "sqlite" && (
            <>
              <Labeled label={t("Origen")}>
                <Select value={o.mode} options={[["table", t("Tabla o vista")], ["query", t("Consulta SELECT")]]} onChange={(mode) => set({ mode })} />
              </Labeled>
              {o.mode === "table" ? (
                <Labeled label={t("Tabla")}>
                  <Select value={o.table} options={(info.tables ?? []).map((s) => [s, s])} onChange={(table) => set({ table })} />
                </Labeled>
              ) : (
                <Labeled label={t("Consulta")} help={t("La base se abre en modo de solo lectura.")}>
                  <textarea className="field num" rows={4} spellCheck={false} value={o.query} onChange={(e) => set({ query: e.target.value })} />
                </Labeled>
              )}
            </>
          )}
          <p className="text-[11.5px] text-ink-3">{t("Tamaño del archivo: {}", megabytes(info.size))}</p>
        </div>
      )}
      {error && <p className="mt-3 rounded-sm bg-bad-soft px-3 py-2 text-bad">{error}</p>}
    </Modal>
  );
}

export function SamplesDialog() {
  const samples = useStore((s) => s.catalog.samples);
  return (
    <Modal title={t("Datos de muestra")} onClose={close}>
      <ul className="-m-4 divide-y divide-line">
        {samples.map((s) => (
          <li key={s.name}>
            <button type="button" className="w-full px-4 py-2.5 text-left hover:bg-hover" onClick={() => { close(); void attempt(() => loadDataset({ type: "sample", name: s.name })); }}>
              <b className="block font-semibold">{s.title}</b>
              <span className="text-ink-2">{s.description}</span>
            </button>
          </li>
        ))}
      </ul>
    </Modal>
  );
}

interface Preview {
  result_rows: number;
  left_rows: number;
  right_rows: number;
  left_matched: number;
  right_matched: number;
  columns: string[];
  sample: Cell[][];
  unmatched_left_columns: string[];
  unmatched_left: Cell[][];
  unmatched_right_columns: string[];
  unmatched_right: Cell[][];
}
function PreviewTable({ columns, rows }: { columns: string[]; rows: Cell[][] }) {
  if (!rows.length) return <p className="px-3 py-3 text-ink-2">{t("No hay filas.")}</p>;
  return (
    <div className="max-h-52 overflow-auto">
      <table className="text-left">
        <thead className="sticky top-0 bg-subtle">
          <tr>
            {columns.map((c, i) => (
              <th key={i} className="whitespace-nowrap border-b border-line px-3 py-1 text-[11.5px] font-semibold">
                {c}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r, i) => (
            <tr key={i} className="border-b border-line last:border-0">
              {r.map((v, k) => (
                <td key={k} className={cx("whitespace-nowrap px-3 py-0.5", typeof v === "number" && "num text-right")}>
                  {plainCell(v)}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const joins = () => [
  { id: "inner", label: t("Interna"), text: t("Solo filas con pareja"), left: false, both: true, right: false },
  { id: "left", label: t("Izquierda"), text: t("Todas las de la izquierda"), left: true, both: true, right: false },
  { id: "outer", label: t("Completa"), text: t("Todas las filas"), left: true, both: true, right: true },
  { id: "anti", label: t("Excluyente"), text: t("Izquierda sin pareja"), left: true, both: false, right: false },
];
function Venn({ left, both, right }: { left: boolean; both: boolean; right: boolean }) {
  const on = "var(--accent)", off = "transparent";
  return (
    <svg viewBox="0 0 48 28" className="h-7 w-12" aria-hidden>
      <path d="M24 5.5A12 12 0 1 0 24 22.5A12 12 0 0 1 24 5.5Z" fill={left ? on : off} opacity=".55" />
      <path d="M24 5.5A12 12 0 0 1 24 22.5A12 12 0 0 1 24 5.5Z" fill={both ? on : off} opacity=".55" />
      <path d="M24 5.5A12 12 0 1 1 24 22.5A12 12 0 0 0 24 5.5Z" fill={right ? on : off} opacity=".55" />
      <circle cx="15.5" cy="14" r="12" fill="none" stroke="var(--ink-3)" />
      <circle cx="32.5" cy="14" r="12" fill="none" stroke="var(--ink-3)" />
    </svg>
  );
}
export function JoinDialog() {
  const datasets = useStore((s) => s.datasets).filter((d) => !d.error);
  const active = useStore((s) => s.active);
  const [left, setLeft] = useState(active ?? datasets[0].id);
  const [right, setRight] = useState(datasets.find((d) => d.id !== (active ?? datasets[0].id))?.id ?? datasets[0].id);
  const [kind, setKind] = useState("inner");
  const l = datasets.find((d) => d.id === left)!, r = datasets.find((d) => d.id === right)!;
  const guess = (a: DatasetInfo, b: DatasetInfo): [string, string][] => {
    const same = a.columns.find((c) => b.columns.some((x) => x.name === c.name && x.kind === c.kind));
    return [[same?.name ?? a.columns[0].name, same?.name ?? b.columns[0].name]];
  };
  const [keys, setKeys] = useState<[string, string][]>(() => guess(l, r));
  const [name, setName] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [view, setView] = useState("sample");
  const spec = { kind, left_on: keys.map((k) => k[0]), right_on: keys.map((k) => k[1]) };
  const request = JSON.stringify([left, right, spec]);
  useEffect(() => {
    let live = true;
    setError(null);
    const t = setTimeout(
      () =>
        call<Preview>("join_preview", { left, right, spec }).then(
          (p) => live && setPreview(p),
          (e) => {
            if (!live) return;
            setPreview(null);
            setError(asError(e).message);
          },
        ),
      150,
    );
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [request]);
  const options = datasets.map((d): [string, string] => [d.id, d.name]);
  const change = (a: string, b: string) => {
    setLeft(a);
    setRight(b);
    setKeys(guess(datasets.find((d) => d.id === a)!, datasets.find((d) => d.id === b)!));
  };
  const accept = () =>
    void attempt(async () => {
      const d = await call<DatasetInfo>("join", { left, right, spec, name: name.trim() || null });
      close();
      useStore.setState({ datasets: await call<DatasetInfo[]>("datasets"), dirty: true, module: "datos" });
      selectDataset(d.id);
    });
  const views: [string, string, string[], Cell[][]][] = preview
    ? [
        ["sample", t("Resultado ({} filas)", num(preview.result_rows, 0)), preview.columns, preview.sample],
        ["left", t("Sin pareja a la izquierda ({})", num(preview.left_rows - preview.left_matched, 0)), preview.unmatched_left_columns, preview.unmatched_left],
        ["right", t("Sin pareja a la derecha ({})", num(preview.right_rows - preview.right_matched, 0)), preview.unmatched_right_columns, preview.unmatched_right],
      ]
    : [];
  return (
    <Modal title={t("Unir tablas")} width={820} onClose={close} footer={<><Button onClick={close}>{t("Cancelar")}</Button><Button variant="primary" disabled={!preview || !preview.result_rows} onClick={accept}>{t("Crear tabla unida")}</Button></>}>
      <div className="grid grid-cols-[1fr_1fr] gap-3">
        <Labeled label={t("Tabla izquierda")}><Select value={left} options={options} onChange={(v) => change(v, right)} /></Labeled>
        <Labeled label={t("Tabla derecha")}><Select value={right} options={options} onChange={(v) => change(left, v)} /></Labeled>
      </div>
      <div className="mt-3 grid grid-cols-4 gap-2" role="radiogroup" aria-label={t("Tipo de unión")}>
        {joins().map((j) => (
          <button key={j.id} type="button" role="radio" aria-checked={kind === j.id} className={cx("flex items-center gap-2 rounded-md border px-2 py-1.5 text-left hover:bg-hover", kind === j.id ? "border-accent bg-accent-soft" : "border-line-strong")} onClick={() => setKind(j.id)}>
            <Venn {...j} />
            <span>
              <b className="block font-semibold">{j.label}</b>
              <span className="text-[11px] text-ink-2">{j.text}</span>
            </span>
          </button>
        ))}
      </div>
      <p className="mb-1 mt-3 text-[11.5px] text-ink-2">{t("Columnas que deben coincidir")}</p>
      {keys.map((k, i) => (
        <div key={i} className="mb-1.5 flex items-center gap-2">
          <Select label={t("Columna izquierda")} value={k[0]} options={columnsOf(l, "any").map((c) => [c, c])} onChange={(v) => setKeys(keys.map((x, n) => (n === i ? [v, x[1]] : x)))} />
          <ArrowRight size={14} className="shrink-0 text-ink-3" aria-hidden />
          <Select label={t("Columna derecha")} value={k[1]} options={columnsOf(r, "any").map((c) => [c, c])} onChange={(v) => setKeys(keys.map((x, n) => (n === i ? [x[0], v] : x)))} />
          <IconButton icon={Trash2} label={t("Quitar par")} disabled={keys.length === 1} onClick={() => setKeys(keys.filter((_, n) => n !== i))} />
        </div>
      ))}
      <div className="flex items-end justify-between gap-3">
        <Button variant="ghost" onClick={() => setKeys([...keys, [l.columns[0].name, r.columns[0].name]])}>{t("Añadir otra columna")}</Button>
        <Labeled label={t("Nombre de la tabla nueva")} className="w-64">
          <TextInput live placeholder={`${l.name} + ${r.name}`} value={name} onChange={setName} />
        </Labeled>
      </div>
      {error && <p className="mt-3 rounded-sm bg-bad-soft px-3 py-2 text-bad">{error}</p>}
      {preview && (
        <div className="mt-3 overflow-hidden rounded-md border border-line">
          <div className="flex border-b border-line bg-subtle">
            {views.map(([id, label]) => (
              <button key={id} type="button" aria-pressed={view === id} className={cx("px-3 py-1.5 hover:bg-hover", view === id && "bg-surface font-semibold")} onClick={() => setView(id)}>
                {label}
              </button>
            ))}
          </div>
          {views.filter(([id]) => id === view).map(([id, , c, rows]) => <PreviewTable key={id} columns={c} rows={rows} />)}
        </div>
      )}
      {preview && preview.result_rows > Math.max(preview.left_rows, preview.right_rows) && <p className="mt-2 text-warn">{t("La unión tiene más filas que las tablas de origen porque hay claves repetidas.")}</p>}
    </Modal>
  );
}

export function SettingsDialog() {
  const saved = useStore((s) => s.settings);
  const [s, setS] = useState(saved);
  const [error, setError] = useState<string | null>(null);
  const set = (c: Partial<typeof s>) => setS({ ...s, ...c });
  const accept = async () => {
    try {
      const mcp = await applySettings(s);
      if (mcp.error) setError(mcp.error);
      else close();
    } catch (e) {
      setError(asError(e).message);
    }
  };
  const folder = async () => {
    const p = await open({ title: t("Carpeta permitida"), directory: true, multiple: false });
    if (typeof p === "string" && !s.mcp_folders.includes(p)) set({ mcp_folders: [...s.mcp_folders, p] });
  };
  const token = () => set({ mcp_token: [...crypto.getRandomValues(new Uint8Array(24))].map((b) => b.toString(16).padStart(2, "0")).join("") });
  const group = "border-b border-line pb-4 mb-4 last:border-0 last:mb-0 last:pb-0 space-y-3";
  return (
    <Modal title={t("Ajustes")} width={600} onClose={close} footer={<><Button onClick={close}>{t("Cancelar")}</Button><Button variant="primary" onClick={() => void accept()}>{t("Guardar ajustes")}</Button></>}>
      <section className={group}>
        <h3 className="font-semibold">{t("General")}</h3>
        <div className="grid grid-cols-2 gap-3">
          <Labeled label={t("Idioma")}><Select value={s.lang} options={[["es", "Español"], ["en", "English"]]} onChange={(v) => set({ lang: v as Lang })} /></Labeled>
          <Labeled label={t("Tema")}><Select value={s.theme} options={[["light", t("Claro")], ["dark", t("Oscuro")]]} onChange={(v) => set({ theme: v as "light" | "dark" })} /></Labeled>
          <Labeled label={t("Hilos de cálculo")}><NumberInput integer min={1} max={64} value={s.threads} onChange={(v) => v && set({ threads: v })} /></Labeled>
          <Labeled label={t("Caché de datos (MB)")}><NumberInput integer min={64} max={65536} value={s.memory_mb} onChange={(v) => v && set({ memory_mb: v })} /></Labeled>
        </div>
        <p className="text-[11.5px] text-ink-3">{t("Al llegar al límite se descargan los conjuntos menos usados; se vuelven a leer cuando hacen falta. La lectura de archivos usa los hilos nuevos después de reiniciar.")}</p>
      </section>
      <section className={group}>
        <h3 className="font-semibold">{t("Servidor MCP")}</h3>
        <Check checked={s.mcp_enabled} onChange={(mcp_enabled) => set({ mcp_enabled })}>{t("Aceptar clientes MCP externos de este equipo")}</Check>
        <div className="grid grid-cols-[110px_1fr_auto] items-end gap-3">
          <Labeled label={t("Puerto")}><NumberInput integer min={1024} max={65535} value={s.mcp_port} onChange={(v) => v && set({ mcp_port: v })} /></Labeled>
          <Labeled label={t("Token Bearer (opcional)")}><TextInput live mono placeholder={t("Sin token")} value={s.mcp_token} onChange={(v) => set({ mcp_token: v.trim() })} /></Labeled>
          <Button onClick={token}>{t("Generar")}</Button>
        </div>
        <Check checked={s.auto_focus} onChange={(auto_focus) => set({ auto_focus })}>{t("Auto-enfocar en vivo cada resultado que llegue por MCP")}</Check>
        <div>
          <div className="flex items-center justify-between">
            <span className="text-ink-2">{t("Carpetas permitidas para los clientes")}</span>
            <Button variant="ghost" icon={FolderPlus} onClick={() => void attempt(folder)}>{t("Añadir carpeta")}</Button>
          </div>
          {s.mcp_folders.length === 0 ? (
            <p className="text-[11.5px] text-ink-3">{t("Sin lista, los clientes pueden leer cualquier archivo de datos local al que tengas acceso y guardar informes donde indiquen.")}</p>
          ) : (
            <ul className="mt-1 divide-y divide-line rounded-sm border border-line">
              {s.mcp_folders.map((f) => (
                <li key={f} className="flex items-center pl-2">
                  <span className="min-w-0 flex-1 truncate" title={f}>{f}</span>
                  <IconButton icon={Trash2} label={t("Quitar {}", f)} onClick={() => set({ mcp_folders: s.mcp_folders.filter((x) => x !== f) })} />
                </li>
              ))}
            </ul>
          )}
        </div>
      </section>
      {error && <p className="mt-3 rounded-sm bg-bad-soft px-3 py-2 text-bad">{error}</p>}
    </Modal>
  );
}

export function SaveModelDialog() {
  const kind = useStore(kindOf);
  const [name, setName] = useState(kind ? KIND_LABEL[kind] : "");
  const accept = () => {
    saveModel(name);
    close();
  };
  return (
    <Modal title={t("Guardar análisis")} width={400} onClose={close} footer={<><Button onClick={close}>{t("Cancelar")}</Button><Button variant="primary" onClick={accept}>{t("Guardar")}</Button></>}>
      <form onSubmit={(e) => { e.preventDefault(); accept(); }}>
        <Labeled label={t("Nombre")} help={t("Guarda la configuración actual para volver a ejecutarla desde el explorador.")}>
          <TextInput live value={name} onChange={setName} />
        </Labeled>
      </form>
    </Modal>
  );
}

export function RecoveryDialog() {
  const list = useStore((s) => s.recoverable);
  return (
    <Modal title={t("Trabajo sin guardar")} width={520} onClose={close} footer={<Button onClick={close}>{t("Decidir más tarde")}</Button>}>
      <p className="mb-3 text-ink-2">{t("StatAxis se cerró de forma inesperada y conserva una copia de lo que no se había guardado.")}</p>
      <ul className="divide-y divide-line rounded-md border border-line">
        {list.map((r) => (
          <li key={r.id} className="flex items-center gap-2 px-3 py-2">
            <span className="min-w-0 flex-1">
              <b className="block truncate font-semibold">{r.name || t("Proyecto sin título")}</b>
              <span className="block truncate text-[11.5px] text-ink-3" title={r.path ?? undefined}>{new Date(r.saved_at).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" })}{r.path ? ` · ${r.path}` : ""}</span>
            </span>
            <Button variant="danger" onClick={() => void attempt(() => discardWork(r))}>{t("Descartar")}</Button>
            <Button variant="primary" onClick={() => void attempt(() => recoverWork(r))}>{t("Recuperar")}</Button>
          </li>
        ))}
      </ul>
    </Modal>
  );
}

export function ShortcutsDialog() {
  const groups: [string, [string, string][]][] = [
    [t("General"), [["Ctrl+K", t("Buscar una orden")], ["Ctrl+Enter", t("Ejecutar el análisis actual")], ["Ctrl+S", t("Guardar proyecto")], ["Ctrl+E", t("Exportar informe en HTML")], ["F9", t("Guardar residuos y predichos en la tabla")], ["Ctrl+B", t("Mostrar u ocultar los paneles laterales")], ["Ctrl+J", t("Mostrar u ocultar el panel inferior")]]],
    [t("Tabla"), [["Ctrl+F", t("Buscar y reemplazar")], ["F2", t("Editar la celda")], ["Enter / Tab", t("Aceptar y bajar, o pasar a la derecha")], [t("Supr"), t("Vaciar la selección")], [t("Mayús + flechas"), t("Ampliar la selección")], ["Ctrl+C / X / V", t("Copiar, cortar y pegar")], ["Ctrl+D / Ctrl+R", t("Rellenar hacia abajo o a la derecha")], ["Ctrl+Z / Ctrl+Y", t("Deshacer y rehacer")], ["Ctrl+A", t("Seleccionar todo")]]],
  ];
  return (
    <Modal title={t("Atajos de teclado")} width={480} onClose={close}>
      {groups.map(([title, keys]) => (
        <section key={title} className="mb-4 last:mb-0">
          <h3 className="mb-1.5 font-semibold">{title}</h3>
          <dl className="grid grid-cols-[150px_1fr] gap-y-1">
            {keys.map(([k, text]) => (
              <Fragment key={k}>
                <dt className="num text-ink-3">{k}</dt>
                <dd>{text}</dd>
              </Fragment>
            ))}
          </dl>
        </section>
      ))}
    </Modal>
  );
}

interface Command {
  label: string;
  group: string;
  run: () => void;
}
const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
export function Palette() {
  const s = useStore();
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLUListElement>(null);
  const commands = useMemo<Command[]>(() => {
    const tool = (dialog: Dialog) => () => { goTo("datos"); useStore.setState({ dialog }); };
    const go = (f: () => unknown) => () => void attempt(async () => f());
    return [
      { label: t("Ejecutar el análisis actual"), group: "Ctrl+Enter", run: () => void run() },
      ...MODULES.map((m) => ({ label: t("Ir a {}", m.label), group: t("Módulo"), run: () => goTo(m.id) })),
      ...Object.values(FAMILIES).flatMap((f) => f!.flatMap((g) => g.items.flatMap((i) => i.menu ?? [i]).map((i) => ({ label: `${g.label}: ${i.label}`, group: t("Análisis"), run: () => { goTo(moduleOf(i.kind)); if (i.dialog) useStore.setState({ dialog: i.dialog }); else choose(i.kind, i.preset); } })))),
      { label: t("Simulación de Monte Carlo"), group: t("Análisis"), run: () => choose("risk.monte_carlo") },
      ...s.catalog.optimization_templates.map((x) => ({ label: t("Plantilla: {}", x.title), group: "Solver", run: () => openTemplate(x.id) })),
      { label: t("Importar datos"), group: t("Datos"), run: () => useStore.setState({ dialog: "import" }) },
      { label: t("Nueva tabla"), group: t("Datos"), run: go(newTable) },
      ...(s.datasets.length > 1 ? [{ label: t("Unir tablas"), group: t("Datos"), run: () => useStore.setState({ dialog: "join" }) }] : []),
      ...(s.active ? ([[t("Columna calculada"), () => editColumn("formula")], [t("Transformar columna"), () => editColumn("transform")], [t("Recodificar columna"), () => editColumn("recode")], [t("Dividir columna"), () => editColumn("split")], [t("Combinar columnas"), () => editColumn("combine")], [t("Columna aleatoria"), tool("random")], [t("Ordenar filas"), tool("sort")], [t("Filtrar filas"), tool("filter")], [t("Quitar duplicados"), tool("dedupe")], [t("Buscar y reemplazar"), tool("find")], [t("Apilar o desapilar"), tool("reshape")], [t("Exportar datos a Excel o CSV"), go(() => exportTable(activeDataset(s)!))]] as [string, () => void][]).map(([label, act]) => ({ label, group: t("Datos"), run: act })) : []),
      ...s.catalog.samples.map((x) => ({ label: t("Cargar muestra: {}", x.title), group: t("Datos"), run: go(() => loadDataset({ type: "sample", name: x.name })) })),
      ...s.datasets.map((d) => ({ label: t("Usar {}", d.name), group: t("Conjunto"), run: () => selectDataset(d.id) })),
      ...s.project.models.map((m) => ({ label: m.name, group: t("Análisis guardado"), run: () => openModel(m.id) })),
      ...[...s.results].reverse().slice(0, 30).map((r) => ({ label: `${r.title} · ${r.subtitle}`, group: t("Resultado"), run: go(() => openResult(r.id)) })),
      { label: t("Atajos de teclado"), group: t("Ayuda"), run: () => useStore.setState({ dialog: "shortcuts" }) },
      { label: t("Nuevo proyecto en blanco"), group: t("Proyecto"), run: go(newProject) },
      { label: t("Abrir proyecto"), group: t("Proyecto"), run: go(() => openProject()) },
      { label: t("Guardar proyecto"), group: "Ctrl+S", run: go(() => saveProject()) },
      { label: t("Exportar informe en HTML"), group: "Ctrl+E", run: go(() => exportReport("html")) },
      { label: t("Exportar informe a Word"), group: t("Informe"), run: go(() => exportReport("docx")) },
      { label: t("Imprimir informe o guardar como PDF"), group: t("Informe"), run: go(printReport) },
      { label: t("Cambiar entre tema claro y oscuro"), group: t("Ajustes"), run: go(() => applySettings({ ...s.settings, theme: s.settings.theme === "dark" ? "light" : "dark" })) },
      { label: t("Liberar la caché de datos"), group: t("Ajustes"), run: go(releaseMemory) },
      { label: t("Abrir ajustes"), group: t("Ajustes"), run: () => useStore.setState({ dialog: "settings" }) },
    ];
  }, []);
  const words = plain(query).split(/\s+/).filter(Boolean);
  // The exact name goes first, then those that contain the whole phrase.
  const phrase = words.join(" ");
  const distance = (c: Command) => {
    const label = plain(c.label), name = label.slice(label.indexOf(": ") + 1).trim();
    return name === phrase ? 0 : name.startsWith(phrase) ? 1 : label.includes(phrase) ? 2 : 3;
  };
  const found = commands.filter((c) => words.every((w) => plain(`${c.label} ${c.group}`).includes(w))).map((c) => [distance(c), c] as const).sort((a, b) => a[0] - b[0]).map(([, c]) => c).slice(0, 60);
  const index = Math.min(at, found.length - 1);
  useEffect(() => {
    void list.current?.children[index]?.scrollIntoView({ block: "nearest" });
  }, [index]);
  const execute = (c?: Command) => {
    if (!c) return;
    close();
    c.run();
  };
  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/25 pt-[11vh]" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div role="dialog" aria-modal="true" aria-label={t("Paleta de órdenes")} className="enter card w-[580px] max-w-[92vw] overflow-hidden shadow-[0_8px_28px_rgba(0,0,0,0.16)]">
        <input
          autoFocus
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-list"
          aria-activedescendant={found[index] ? `cmd-${index}` : undefined}
          aria-label={t("Buscar una orden")}
          placeholder={t("Busca un análisis, un conjunto de datos o una orden")}
          className="h-11 w-full border-b border-line bg-transparent px-4 text-[14px] !outline-none"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setAt(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") close();
            if (e.key === "Enter" && !e.ctrlKey) {
              // Otherwise the key would also reach the dialog that opens.
              e.preventDefault();
              execute(found[index]);
            }
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              setAt((index + (e.key === "ArrowDown" ? 1 : -1) + found.length) % Math.max(found.length, 1));
            }
            if (e.key === "Tab") e.preventDefault();
          }}
        />
        <ul ref={list} id="palette-list" role="listbox" aria-label={t("Órdenes")} className="max-h-[46vh] overflow-y-auto py-1">
          {found.map((c, i) => (
            <li key={i} id={`cmd-${i}`} role="option" aria-selected={i === index} className={cx("flex h-8 items-center gap-3 px-4", i === index && "bg-hover")} onMouseMove={() => setAt(i)} onClick={() => execute(c)}>
              <span className="min-w-0 flex-1 truncate">{c.label}</span>
              <span className="shrink-0 text-[11px] text-ink-3">{c.group}</span>
            </li>
          ))}
          {!found.length && <li className="px-4 py-3 text-ink-2">{t("Ninguna orden coincide con «{}».", query)}</li>}
        </ul>
      </div>
    </div>
  );
}
