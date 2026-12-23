import { CHART, isWhatIf, PIVOT } from "../lib/business";
import { ChartForm, PivotForm, WhatIfInspector } from "../modules/Negocio";
import { Plus, RefreshCw, RotateCcw, Database, FileText, Image as ImageIcon, NotebookText, PanelLeftClose, PanelRightClose, Pin, Plug, Table2, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { t } from "../lib/i18n";
import { call } from "../lib/api";
import { auto, megabytes, num, pct } from "../lib/format";
import { KIND_LABEL, METHODS, NEEDS_DATA } from "../lib/methods";
import {
  activeDataset, attempt, choose, currentRecord, goTo, kindOf, newTable, openModel, openResult, patch, recalculate, removeResult, selectDataset, unloadDataset, updateProject, useStore,
} from "../lib/store";
import type { ColumnProfile } from "../lib/types";
import { LinearInspector } from "../modules/Solver";
import { RiskInspector } from "../modules/Riesgo";
import { Mini } from "./Charts";
import { ConditionInput } from "./FormulaInput";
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
          <IconButton icon={Trash2} size={13} label={removeLabel ?? t("Quitar")} onClick={onRemove} />
        </span>
      )}
    </li>
  );
}
const Hint = ({ children }: { children: React.ReactNode }) => <p className="px-2 py-1 text-[11.5px] text-ink-3">{children}</p>;

export function Explorer() {
  const { datasets, active, project, results } = useStore();
  const shown = useStore((s) => currentRecord(s)?.id);
  const stale = results.filter((r) => r.stale).map((r) => r.id);
  const title = (id: string) => results.find((r) => r.id === id)?.title ?? t("Resultado no disponible");
  return (
    <aside aria-label={t("Explorador del proyecto")} className="flex w-56 shrink-0 flex-col border-r border-line bg-surface">
      <header className="flex h-8 shrink-0 items-center justify-between border-b border-line pl-3 pr-1.5">
        <h2 className="font-semibold">{t("Proyecto")}</h2>
        <IconButton icon={PanelLeftClose} label={t("Ocultar explorador (Ctrl+B)")} onClick={() => useStore.setState({ explorer: false })} />
      </header>
      <div className="flex-1 overflow-y-auto [&_section>div]:px-1.5">
        <Panel title={t("Datos")} actions={<IconButton icon={Plus} label={t("Nueva tabla")} onClick={() => void attempt(newTable)} />}>
          <ul>
            {datasets.map((d) => (
              <Row key={d.id} icon={Table2} label={d.name} detail={d.error ? "error" : num(d.rows, 0)} active={d.id === active} title={d.error ?? t("{}: {} filas, {} columnas", d.name, num(d.rows, 0), d.columns.length)} onClick={() => selectDataset(d.id)} onRemove={() => void attempt(() => unloadDataset(d.id))} removeLabel={t("Quitar {} del proyecto", d.name)} />
            ))}
          </ul>
          {!datasets.length && <Hint>{t("Sin conjuntos de datos.")}</Hint>}
        </Panel>
        <Panel title={t("Análisis guardados")}>
          <ul>
            {project.models.map((m) => (
              <Row key={m.id} icon={FileText} label={m.name} title={`${m.name} (${KIND_LABEL[m.kind]})`} onClick={() => openModel(m.id)} onRemove={() => updateProject({ models: project.models.filter((x) => x.id !== m.id) })} />
            ))}
          </ul>
          {!project.models.length && <Hint>{t("Guarda aquí la configuración de un análisis.")}</Hint>}
        </Panel>
        <Panel title={t("Resultados de la sesión")} actions={stale.length > 0 && <IconButton icon={RefreshCw} label={t("Recalcular los {} resultados desactualizados", stale.length)} onClick={() => void recalculate(stale)} />}>
          <ul>
            {[...results].reverse().map((r) => (
              <Row key={r.id} icon={r.origin === "mcp" ? Plug : FileText} label={r.title} detail={r.stale ? "●" : undefined} active={shown === r.id} title={`${r.title}. ${r.subtitle}${r.stale ? t(". Desactualizado: los datos han cambiado") : ""}${r.origin === "mcp" ? t(". Creado por un cliente MCP") : ""}`} onClick={() => void attempt(() => openResult(r.id))} onRemove={() => void attempt(() => removeResult(r.id))} />
            ))}
          </ul>
          {!results.length && <Hint>{t("Todavía no hay resultados.")}</Hint>}
        </Panel>
        <Panel title={t("Informe")}>
          <ul>
            {project.report.map((b) => (
              <Row key={b.id} icon={b.type === "result" ? Pin : b.type === "image" ? ImageIcon : NotebookText} label={b.type === "result" ? title(b.result_id) : b.type === "image" ? b.title || t("Imagen") : b.text || t("Nota")} onClick={() => goTo("informes")} onRemove={() => updateProject({ report: project.report.filter((x) => x.id !== b.id) })} />
            ))}
          </ul>
          {!project.report.length && <Hint>{t("Fija resultados para componer el informe.")}</Hint>}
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
    if (!d) setProfile([]);
    if (d && !d.error) call<ColumnProfile[]>("dataset_profile", { id: d.id }).then((p) => live && setProfile(p), () => undefined);
    return () => {
      live = false;
    };
  }, [d?.id, d?.revision]);
  if (!d) return <p className="p-3 text-ink-2">{t("Carga un conjunto de datos para ver sus propiedades.")}</p>;
  const c = profile.find((p) => p.name === column);
  const n = c?.numeric;
  const facts: [string, string][] = c
    ? [[t("Ausentes"), `${num(c.nulls, 0)} (${pct(c.null_share, 1)})`], [t("Distintos"), num(c.distinct, 0)], ...(n ? ([[t("Media"), n.mean], [t("Mediana"), n.median], [t("Desv. típica"), n.std], [t("RIC"), n.iqr], [t("Asimetría"), n.skewness], [t("Curtosis"), n.kurtosis], [t("Mínimo"), n.min], ["P5", n.p05], ["Q1", n.q1], ["Q3", n.q3], ["P95", n.p95], [t("Máximo"), n.max], [t("Atípicos (RIC)"), n.outliers_iqr], [t("Atípicos (z > 3)"), n.outliers_z]] as [string, number | null][]).map(([k, v]): [string, string] => [k, v === null ? "—" : auto(v)]) : [])]
    : [];
  const numeric = c && (c.kind === "number" || c.kind === "integer");
  const origins: Record<string, string> = {
    sample: t("Conjunto de muestra"),
    join: t("Unión de tablas"),
    table: d.source.from ? t("Tabla del proyecto, a partir de {}", d.source.from.path ?? (d.source.from.type === "join" ? t("Unión de tablas") : t("Conjunto de muestra"))) : t("Tabla del proyecto"),
  };
  const origin = d.source.path ?? (origins[d.source.type] ?? "");
  return (
    <>
      <Panel title={t("Conjunto de datos")}>
        <TextInput label={t("Nombre del conjunto")} value={d.name} onChange={(name) => name.trim() && void attempt(() => call("dataset_rename", { id: d.id, name: name.trim() }))} />
        <dl className="mt-2 space-y-1">
          {[[t("Filas"), num(d.rows, 0)], [t("Columnas"), num(d.columns.length, 0)], [t("En memoria"), d.loaded ? megabytes(d.bytes) : t("Descargado")], [t("Pasos de la receta"), num(d.recipe.length, 0)]].map(([k, v]) => (
            <div key={k} className="flex justify-between">
              <dt className="text-ink-2">{k}</dt>
              <dd className="num">{v}</dd>
            </div>
          ))}
        </dl>
        <p className="selectable mt-2 break-all text-[11px] text-ink-3">{origin}</p>
        <Button className="mt-2 w-full" onClick={() => useStore.setState({ drawer: true, drawerTab: "receta" })}>{t("Editar receta")}</Button>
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
              <Button onClick={() => choose("stats.normality", { column: c.name })}>{t("Normalidad")}</Button>
              <Button onClick={() => choose("stats.fit_distribution", { column: c.name })}>{t("Distribución")}</Button>
            </div>
          )}
        </Panel>
      ) : (
        <p className="p-3 text-ink-2">{t("Pulsa la cabecera de una columna para ver su perfil.")}</p>
      )}
    </>
  );
}

function DatasetPicker() {
  const { datasets, active } = useStore();
  return (
    <Panel title={t("Datos")}>
      {datasets.length ? (
        <select aria-label={t("Conjunto de datos")} className="field" value={active ?? ""} onChange={(e) => selectDataset(e.target.value)}>
          {datasets.map((d) => (
            <option key={d.id} value={d.id}>
              {d.name}
            </option>
          ))}
        </select>
      ) : (
        <Button className="w-full" onClick={() => useStore.setState({ dialog: "import" })}>{t("Importar datos")}</Button>
      )}
    </Panel>
  );
}

export function Inspector() {
  const module = useStore((s) => s.module);
  const kind = useStore(kindOf);
  const record = useStore(currentRecord);
  const seed = useStore((s) => s.project.seed);
  const dataset = useStore(activeDataset);
  const condition = useStore((s) => (kind ? (s.filters[kind] ?? "") : ""));
  let body;
  if (module === "datos") body = <DatasetInspector />;
  else if (module === "riesgo") body = <RiskInspector />;
  else if (kind && isWhatIf(kind)) body = <WhatIfInspector />;
  else if (kind && (METHODS[kind] || kind === PIVOT || kind === CHART))
    body = (
      <>
        <DatasetPicker />
        {kind === PIVOT ? <PivotForm /> : kind === CHART ? <ChartForm /> : <Panel title={KIND_LABEL[kind]} actions={record && <IconButton icon={RotateCcw} label={t("Restaurar valores iniciales")} onClick={() => patch(kind, METHODS[kind].defaults(activeDataset(useStore.getState())))} />}>
          <MethodForm kind={kind} />
        </Panel>}
        {dataset && !dataset.error && dataset.columns.length > 0 && NEEDS_DATA(kind) && (
          <Panel title={t("Selección de filas")}>
            <ConditionInput key={`${dataset.id}/${kind}`} narrow dataset={dataset} value={condition} onChange={(v) => useStore.setState((s) => ({ filters: { ...s.filters, [kind]: v } }))} />
            {!condition.trim() && <p className="mt-1 text-[11px] text-ink-3">{t("Vacía: se usan todas las filas. Los datos no se borran.")}</p>}
          </Panel>
        )}
      </>
    );
  else body = <LinearInspector />;
  return (
    <aside aria-label={t("Inspector")} className="mica flex w-[284px] shrink-0 flex-col border-l border-line">
      <header className="flex h-8 shrink-0 items-center justify-between border-b border-line pl-3 pr-1.5">
        <h2 className="font-semibold">{module === "datos" ? t("Propiedades") : t("Configuración")}</h2>
        <IconButton icon={PanelRightClose} label={t("Ocultar inspector (Ctrl+B)")} onClick={() => useStore.setState({ inspector: false })} />
      </header>
      <div className="flex-1 overflow-y-auto">
        {body}
        {module !== "datos" && (
          <Panel title={t("Reproducibilidad")}>
            <label className="flex items-center justify-between gap-3">
              <span className="text-ink-2">{t("Semilla aleatoria")}</span>
              <span className="w-28">
                <TextInput label={t("Semilla aleatoria")} mono className="text-right" value={String(seed)} onChange={(v) => /^\d{1,15}$/.test(v.trim()) && updateProject({ seed: Number(v.trim()) })} />
              </span>
            </label>
          </Panel>
        )}
      </div>
    </aside>
  );
}
