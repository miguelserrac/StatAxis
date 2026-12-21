import { RotateCcw, Database, FileText, NotebookText, PanelLeftClose, PanelRightClose, Pin, Plug, Table2, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { call } from "../lib/api";
import { auto, megabytes, num, pct } from "../lib/format";
import { KIND_LABEL, METHODS } from "../lib/methods";
import {
  activeDataset, attempt, choose, currentRecord, goTo, kindOf, openModel, openResult, patch, removeResult, selectDataset, unloadDataset, updateProject, useStore,
} from "../lib/store";
import type { ColumnProfile } from "../lib/types";
import { LinearInspector } from "../modules/Solver";
import { RiskInspector } from "../modules/Riesgo";
import { Mini } from "./Charts";
import { MethodForm } from "./MethodForm";
import { Button, cx, IconButton, Panel, TextInput } from "./ui";

function Row({ icon: Icon, label, detail, active, title, onClick, onRemove, removeLabel }: { icon: typeof Database; label: string; detail?: string; active?: boolean; title?: string; onClick: () => void; onRemove?: () => void; removeLabel?: string }) {
  return (
    <li className={cx("group flex h-7 items-center rounded-sm pr-0.5 hover:bg-hover", active && "bg-accent-soft")}>
      <button type="button" title={title ?? label} className="flex h-full min-w-0 flex-1 items-center gap-2 pl-2 text-left" onClick={onClick}>
        <Icon size={13} strokeWidth={1.75} className="shrink-0 text-ink-3" aria-hidden />
        <span className="min-w-0 flex-1 truncate">{label}</span>
        {detail && <span className={cx("num shrink-0 pr-1 text-[10.5px] text-ink-3", onRemove && "group-hover:hidden group-focus-within:hidden")}>{detail}</span>}
      </button>
      {onRemove && (
        <span className="hidden group-focus-within:block group-hover:block">
          <IconButton icon={Trash2} size={13} label={removeLabel ?? "Quitar"} onClick={onRemove} />
        </span>
      )}
    </li>
  );
}
const Hint = ({ children }: { children: React.ReactNode }) => <p className="px-2 py-1 text-[11.5px] text-ink-3">{children}</p>;

export function Explorer() {
  const { datasets, active, project, results } = useStore();
  const shown = useStore((s) => currentRecord(s)?.id);
  const title = (id: string) => results.find((r) => r.id === id)?.title ?? "Resultado no disponible";
  return (
    <aside aria-label="Explorador del proyecto" className="flex w-56 shrink-0 flex-col border-r border-line bg-surface">
      <header className="flex h-8 shrink-0 items-center justify-between border-b border-line pl-3 pr-1.5">
        <h2 className="font-semibold">Proyecto</h2>
        <IconButton icon={PanelLeftClose} label="Ocultar explorador (Ctrl+B)" onClick={() => useStore.setState({ explorer: false })} />
      </header>
      <div className="flex-1 overflow-y-auto [&_section>div]:px-1.5">
        <Panel title="Datos">
          <ul>
            {datasets.map((d) => (
              <Row key={d.id} icon={Table2} label={d.name} detail={d.error ? "error" : num(d.rows, 0)} active={d.id === active} title={d.error ?? `${d.name}: ${num(d.rows, 0)} filas, ${d.columns.length} columnas`} onClick={() => selectDataset(d.id)} onRemove={() => void attempt(() => unloadDataset(d.id))} removeLabel={`Quitar ${d.name} del proyecto`} />
            ))}
          </ul>
          {!datasets.length && <Hint>Sin conjuntos de datos.</Hint>}
        </Panel>
        <Panel title="Análisis guardados">
          <ul>
            {project.models.map((m) => (
              <Row key={m.id} icon={FileText} label={m.name} title={`${m.name} (${KIND_LABEL[m.kind]})`} onClick={() => openModel(m.id)} onRemove={() => updateProject({ models: project.models.filter((x) => x.id !== m.id) })} />
            ))}
          </ul>
          {!project.models.length && <Hint>Guarda aquí la configuración de un análisis.</Hint>}
        </Panel>
        <Panel title="Resultados de la sesión">
          <ul>
            {[...results].reverse().map((r) => (
              <Row key={r.id} icon={r.origin === "mcp" ? Plug : FileText} label={r.title} active={shown === r.id} title={`${r.title}. ${r.subtitle}${r.origin === "mcp" ? ". Creado por un cliente MCP" : ""}`} onClick={() => void attempt(() => openResult(r.id))} onRemove={() => void attempt(() => removeResult(r.id))} />
            ))}
          </ul>
          {!results.length && <Hint>Todavía no hay resultados.</Hint>}
        </Panel>
        <Panel title="Informe">
          <ul>
            {project.report.map((b) => (
              <Row key={b.id} icon={b.type === "result" ? Pin : NotebookText} label={b.type === "result" ? title(b.result_id) : b.text || "Nota"} onClick={() => goTo("informes")} onRemove={() => updateProject({ report: project.report.filter((x) => x.id !== b.id) })} />
            ))}
          </ul>
          {!project.report.length && <Hint>Fija resultados para componer el informe.</Hint>}
        </Panel>
      </div>
    </aside>
  );
}

function DatasetInspector() {
  const d = useStore(activeDataset);
  const column = useStore((s) => s.column);
  const [profile, setProfile] = useState<ColumnProfile[]>([]);
  useEffect(() => {
    let live = true;
    setProfile([]);
    if (d && !d.error) call<ColumnProfile[]>("dataset_profile", { id: d.id }).then((p) => live && setProfile(p), () => undefined);
    return () => {
      live = false;
    };
  }, [d?.id, d?.recipe]);
  if (!d) return <p className="p-3 text-ink-2">Carga un conjunto de datos para ver sus propiedades.</p>;
  const c = profile.find((p) => p.name === column);
  const n = c?.numeric;
  const facts: [string, string][] = c
    ? [["Ausentes", `${num(c.nulls, 0)} (${pct(c.null_share, 1)})`], ["Distintos", num(c.distinct, 0)], ...(n ? ([["Media", n.mean], ["Mediana", n.median], ["Desv. típica", n.std], ["RIC", n.iqr], ["Asimetría", n.skewness], ["Curtosis", n.kurtosis], ["Mínimo", n.min], ["P5", n.p05], ["Q1", n.q1], ["Q3", n.q3], ["P95", n.p95], ["Máximo", n.max], ["Atípicos (RIC)", n.outliers_iqr], ["Atípicos (z > 3)", n.outliers_z]] as [string, number | null][]).map(([k, v]): [string, string] => [k, v === null ? "—" : auto(v)]) : [])]
    : [];
  const numeric = c && (c.kind === "number" || c.kind === "integer");
  const origin = d.source.path ?? (d.source.type === "sample" ? "Conjunto de muestra" : "Unión de tablas");
  return (
    <>
      <Panel title="Conjunto de datos">
        <TextInput label="Nombre del conjunto" value={d.name} onChange={(name) => name.trim() && void attempt(() => call("dataset_rename", { id: d.id, name: name.trim() }))} />
        <dl className="mt-2 space-y-1">
          {[["Filas", num(d.rows, 0)], ["Columnas", num(d.columns.length, 0)], ["En memoria", d.loaded ? megabytes(d.bytes) : "Descargado"], ["Pasos de la receta", num(d.recipe.length, 0)]].map(([k, v]) => (
            <div key={k} className="flex justify-between">
              <dt className="text-ink-2">{k}</dt>
              <dd className="num">{v}</dd>
            </div>
          ))}
        </dl>
        <p className="selectable mt-2 break-all text-[11px] text-ink-3">{origin}</p>
        <Button className="mt-2 w-full" onClick={() => useStore.setState({ drawer: true, drawerTab: "receta" })}>
          Editar receta
        </Button>
      </Panel>
      {c ? (
        <Panel title={c.name}>
          <Mini kind="bars" values={c.bins} height={64} />
          <p className="num mt-0.5 flex justify-between gap-2 text-[10.5px] text-ink-3">
            <span className="truncate">{c.bin_labels[0]}</span>
            <span className="truncate">{c.bin_labels[c.bin_labels.length - 1]}</span>
          </p>
          <dl className="mt-2 space-y-1">
            {facts.map(([k, v]) => (
              <div key={k} className="flex justify-between">
                <dt className="text-ink-2">{k}</dt>
                <dd className="num selectable">{v}</dd>
              </div>
            ))}
          </dl>
          {numeric && (
            <div className="mt-3 grid grid-cols-2 gap-2">
              <Button onClick={() => choose("stats.normality", { column: c.name })}>Normalidad</Button>
              <Button onClick={() => choose("stats.fit_distribution", { column: c.name })}>Distribución</Button>
            </div>
          )}
        </Panel>
      ) : (
        <p className="p-3 text-ink-2">Pulsa la cabecera de una columna para ver su perfil.</p>
      )}
    </>
  );
}

function DatasetPicker() {
  const { datasets, active } = useStore();
  return (
    <Panel title="Datos">
      {datasets.length ? (
        <select aria-label="Conjunto de datos" className="field" value={active ?? ""} onChange={(e) => selectDataset(e.target.value)}>
          {datasets.map((d) => (
            <option key={d.id} value={d.id}>
              {d.name}
            </option>
          ))}
        </select>
      ) : (
        <Button className="w-full" onClick={() => useStore.setState({ dialog: "import" })}>
          Importar datos
        </Button>
      )}
    </Panel>
  );
}

export function Inspector() {
  const module = useStore((s) => s.module);
  const kind = useStore(kindOf);
  const record = useStore(currentRecord);
  const seed = useStore((s) => s.project.seed);
  let body;
  if (module === "datos") body = <DatasetInspector />;
  else if (module === "riesgo") body = <RiskInspector />;
  else if (kind && METHODS[kind])
    body = (
      <>
        <DatasetPicker />
        <Panel title={KIND_LABEL[kind]} actions={record && <IconButton icon={RotateCcw} label="Restaurar valores iniciales" onClick={() => patch(kind, METHODS[kind].defaults(activeDataset(useStore.getState())))} />}>
          <MethodForm kind={kind} />
        </Panel>
      </>
    );
  else body = <LinearInspector />;
  return (
    <aside aria-label="Inspector" className="mica flex w-[284px] shrink-0 flex-col border-l border-line">
      <header className="flex h-8 shrink-0 items-center justify-between border-b border-line pl-3 pr-1.5">
        <h2 className="font-semibold">{module === "datos" ? "Propiedades" : "Configuración"}</h2>
        <IconButton icon={PanelRightClose} label="Ocultar inspector (Ctrl+B)" onClick={() => useStore.setState({ inspector: false })} />
      </header>
      <div className="flex-1 overflow-y-auto">
        {body}
        {module !== "datos" && (
          <Panel title="Reproducibilidad">
            <label className="flex items-center justify-between gap-3">
              <span className="text-ink-2">Semilla aleatoria</span>
              <span className="w-28">
                <TextInput label="Semilla aleatoria" mono className="text-right" value={String(seed)} onChange={(v) => /^\d{1,15}$/.test(v.trim()) && updateProject({ seed: Number(v.trim()) })} />
              </span>
            </label>
          </Panel>
        )}
      </div>
    </aside>
  );
}
