import { ArrowLeftRight, ArrowRight, Copy, ImageDown, Maximize2, Minus, Palette, Plus, RefreshCw } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { t } from "../lib/i18n";
import { call } from "../lib/api";
import { auto, display, num, pct } from "../lib/format";
import { attempt, copyChart, patch, recalculate, run, saveChart, toast, useStore } from "../lib/store";
import type { Assumption, Chart, Json, Metric, QuickAction, ResultRecord, Section } from "../lib/types";
import { ChartEditor } from "./ChartEditor";
import { ChartView } from "./Charts";
import { TableView } from "./Tables";
import { Button, cx, IconButton, Modal, NumberInput, Slider, StatusIcon, statusStyle } from "./ui";

const TONE = { ok: "text-ok", warn: "text-warn", violated: "text-bad" } as const;

/** Millions are abbreviated; the exact figure is in the tooltip. */
function brief(m: Metric): string {
  const big = typeof m.value === "number" && ["auto", "money"].includes(m.format) && Math.abs(m.value) >= 1e6 && Math.abs(m.value) < 1e12;
  return big ? `${num((m.value as number) / 1e6, 2)} M` : display(m.value, m.format);
}

export function Kpis({ metrics }: { metrics: Metric[] }) {
  if (!metrics.length) return null;
  return (
    <dl className="card mb-3 flex flex-wrap overflow-hidden">
      {metrics.map((m) => (
        <div key={m.key} className="-ml-px -mt-px min-w-[104px] flex-1 border-l border-t border-line px-3 py-2">
          <dt className="truncate text-[11px] text-ink-3" title={m.label}>
            {m.label}
          </dt>
          <dd className={cx("selectable truncate text-[16px] font-semibold leading-6", typeof m.value === "number" && "num", m.tone && TONE[m.tone])} title={display(m.value, m.format)}>
            {brief(m)}
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** Computes the result again with some changes over its own parameters. */
function rerun(r: ResultRecord, changes: Json, filter = r.filter ?? "") {
  useStore.setState((s) => ({ filters: { ...s.filters, [r.kind]: filter } }));
  void run(r.kind, { ...r.params, ...changes });
}
/** Condition that keeps the current selection without some rows. */
const without = (r: ResultRecord, filters: string[]) => [r.filter && (/[|]|\b(o|or)\b/i.test(r.filter) ? `(${r.filter})` : r.filter), ...filters].filter(Boolean).join(" & ");

function applyAction(r: ResultRecord, a: QuickAction) {
  useStore.setState((s) => ({ filters: { ...s.filters, [a.kind]: a.filter ? without(r, [a.filter]) : (r.filter ?? "") } }));
  void run(a.kind, a.kind === r.kind ? a.params : { ...r.params, ...a.params });
}

/** Problems first; what is fine is summarised in one line. */
export function Assumptions({ record, all }: { record: ResultRecord; all?: boolean }) {
  const list = all ? record.assumptions : record.assumptions.filter((a) => a.status !== "ok");
  const fine = record.assumptions.length - record.assumptions.filter((a) => a.status !== "ok").length;
  if (!record.assumptions.length) return null;
  if (!list.length)
    return (
      <p className="mb-3 flex items-center gap-2 rounded-lg border border-line bg-ok-soft px-3 py-2">
        <StatusIcon status="ok" />
        {record.assumptions.length === 1 ? t("La comprobación realizada se cumple.") : t("Se cumplen las {} comprobaciones realizadas.", record.assumptions.length)}
      </p>
    );
  return (
    <ul className="card mb-3 divide-y divide-line overflow-hidden">
      {list.map((a: Assumption) => (
        <li key={a.key} className={cx("flex items-start gap-2.5 px-3 py-2", statusStyle(a.status).soft)}>
          <span className="mt-0.5">
            <StatusIcon status={a.status} />
          </span>
          <div className="selectable min-w-0 flex-1">
            <span className="font-semibold">{a.name}</span>
            {a.statistic !== null && <span className="num ml-2 text-[11px] text-ink-2">{t("est. {}", auto(a.statistic))}</span>}
            {a.p_value !== null && <span className="num ml-2 text-[11px] text-ink-2">p {a.p_value < 0.001 ? "" : "= "}{display(a.p_value, "p_value")}</span>}
            <p className="text-ink-2">{a.explanation}</p>
          </div>
          {a.action && (
            <Button onClick={() => applyAction(record, a.action!)} title={t("Vuelve a ejecutar el análisis con esta opción")}>
              {a.action.label}
              <ArrowRight size={13} aria-hidden />
            </Button>
          )}
        </li>
      ))}
      {!all && fine > 0 && <li className="px-3 py-1.5 text-[11.5px] text-ink-3">{fine === 1 ? t("Otra comprobación se cumple. Detalle en Diagnósticos.") : t("Otras {} comprobaciones se cumplen. Detalle en Diagnósticos.", fine)}</li>}
    </ul>
  );
}

function ChartCard({ chart, id, wide, tools, onPick, onZoom, onEdit }: { chart: Chart; id: string; wide: boolean; tools?: ReactNode; onPick?: (x: number, y: number) => void; onZoom: () => void; onEdit: () => void }) {
  return (
    <figure className={cx("card min-w-0", wide && "col-span-full")}>
      <figcaption className="flex h-8 items-center justify-between pl-3 pr-1.5">
        <span className="truncate text-[12.5px] font-semibold">{chart.style?.title ?? chart.title}</span>
        <span className="flex shrink-0 items-center gap-0.5">
          {tools}
          <IconButton icon={Palette} size={13} label={t("Editar gráfico")} active={Boolean(chart.style)} onClick={onEdit} />
          <IconButton icon={Copy} size={13} label={t("Copiar gráfico como imagen")} onClick={() => void attempt(() => copyChart(id, chart))} />
          <IconButton icon={ImageDown} size={13} label={t("Guardar gráfico en PNG")} onClick={() => void attempt(() => saveChart(id, chart))} />
          <IconButton icon={Maximize2} size={13} label={t("Ampliar gráfico")} onClick={onZoom} />
        </span>
      </figcaption>
      <div className="px-2 pb-2">
        <ChartView chart={chart} onPick={onPick} />
      </div>
    </figure>
  );
}

/** Controls that change how a chart is computed. */
function toolsOf(record: ResultRecord, c: Chart, busy: boolean): ReactNode {
  if (c.data.type === "histogram" && "bins" in record.params) {
    const n = c.data.counts.length;
    return (
      <>
        <IconButton icon={Minus} size={13} label={t("Menos intervalos")} disabled={busy || n <= 2} onClick={() => rerun(record, { bins: n - 1 })} />
        <span className="num text-[11px] text-ink-2" title={t("Intervalos del histograma")}>{n}</span>
        <IconButton icon={Plus} size={13} label={t("Más intervalos")} disabled={busy || n >= 200} onClick={() => rerun(record, { bins: n + 1 })} />
      </>
    );
  }
  const effect = c.id.startsWith("means:") ? c.id.slice(6) : "";
  if (record.kind === "models.anova" && effect.includes(":")) {
    const swapped = (record.params.swapped ?? []) as string[];
    return <IconButton icon={ArrowLeftRight} size={13} label={t("Intercambiar eje y leyenda")} active={swapped.includes(effect)} disabled={busy} onClick={() => rerun(record, { swapped: swapped.includes(effect) ? swapped.filter((e) => e !== effect) : [...swapped, effect] })} />;
  }
  return null;
}

interface Anomaly {
  label: string;
  filter: string;
  studentized: number;
  severe: boolean;
  /** What to say of it, when it is not a residual. */
  text?: string;
}
/** Rows with an extreme residual, to leave them out one by one or together. */
function Anomalies({ record }: { record: ResultRecord }) {
  const busy = useStore((s) => Boolean(s.job));
  const list = (record.payload?.anomalies ?? []) as Anomaly[];
  if (!list.length) return null;
  const severe = list.filter((a) => a.severe);
  const exclude = (rows: Anomaly[]) => rerun(record, {}, without(record, rows.map((a) => a.filter)));
  return (
    <section className="card mb-3 overflow-hidden">
      <header className="flex min-h-8 flex-wrap items-center gap-2 border-b border-line px-3 py-1">
        <h3 className="flex-1 font-semibold">{(record.payload?.anomalies_title as string | undefined) ?? t("Residuos anómalos")}</h3>
        {severe.length > 0 && severe.length < list.length && <Button disabled={busy} onClick={() => exclude(severe)}>{t("Excluir los de |t| > 3 ({})", severe.length)}</Button>}
        <Button disabled={busy} onClick={() => exclude(list)}>{t("Excluir todos ({})", list.length)}</Button>
      </header>
      <ul className="max-h-56 divide-y divide-line overflow-y-auto">
        {list.map((a) => (
          <li key={a.filter} className="flex items-center gap-3 px-3 py-1">
            <StatusIcon status={a.severe ? "violated" : "warn"} />
            <span className="selectable min-w-0 flex-1 truncate">{a.label}</span>
            <span className="num text-ink-2">{a.text ?? t("residuo estudentizado {}", num(a.studentized, 2))}</span>
            <Button disabled={busy} title={t("Repite el análisis sin esta fila; los datos no se borran")} onClick={() => exclude([a])}>{t("Excluir")}</Button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Equation({ text }: { text: string }) {
  const copy = async () => {
    await navigator.clipboard.writeText(text);
    toast({ tone: "ok", text: t("Ecuación copiada.") });
  };
  return (
    <section className="card mb-3 flex items-start gap-3 px-4 py-2.5">
      <h3 className="shrink-0 font-semibold">{t("Ecuación")}</h3>
      <p className="num selectable min-w-0 flex-1 whitespace-pre-wrap break-words text-[12.5px]">{text}</p>
      <Button icon={Copy} onClick={() => void attempt(copy)}>{t("Copiar")}</Button>
    </section>
  );
}

function ChartsGrid({ record, section }: { record: ResultRecord; section: Section }) {
  const [zoom, setZoom] = useState<Chart | null>(null);
  const [edit, setEdit] = useState<Chart | null>(null);
  const busy = useStore((s) => Boolean(s.job));
  const charts = record.charts.filter((c) => c.section === section);
  if (!charts.length) return null;
  const isWide = (c: Chart) => (c.data.type === "line" && c.data.x_axis === "time") || ["graph", "dendrogram"].includes(c.data.type) || (c.data.type === "means" && c.data.categories.length > 8) || (c.data.type === "heatmap" && c.data.x.length > 8);
  const narrow = charts.filter((c) => !isWide(c));
  const pick = (c: Chart) =>
    record.kind === "stats.correlation" && c.id === "heatmap" && c.data.type === "heatmap" && record.dataset_id
      ? (x: number, y: number) => {
          const d = c.data as Extract<Chart["data"], { type: "heatmap" }>;
          if (d.x[x] !== d.y[y]) void attempt(async () => setZoom(await call<Chart>("scatter", { id: record.dataset_id, x: d.x[x], y: d.y[y] })));
        }
      : undefined;
  return (
    <>
      <div className="mb-3 grid grid-cols-[repeat(auto-fit,minmax(min(100%,360px),1fr))] gap-3">
        {charts.map((c) => (
          <ChartCard key={c.id} chart={c} id={record.id} onEdit={() => setEdit(c)} wide={isWide(c) || (narrow.length % 2 === 1 && c === narrow[narrow.length - 1])} tools={toolsOf(record, c, busy)} onPick={pick(c)} onZoom={() => setZoom(c)} />
        ))}
      </div>
      {record.kind === "stats.correlation" && section === "summary" && <p className="mb-3 text-[11.5px] text-ink-3">{t("Pulsa una celda para ver la dispersión de ese par con su recta de regresión.")}</p>}
      {edit && <ChartEditor id={record.id} chart={edit} onClose={() => setEdit(null)} />}
      {zoom && (
        <Modal title={zoom.style?.title ?? zoom.title} width={1180} onClose={() => setZoom(null)}>
          <ChartView chart={zoom} height={Math.min(620, innerHeight * 0.65)} onPick={pick(zoom)} />
        </Modal>
      )}
    </>
  );
}

function Interpretation({ record }: { record: ResultRecord }) {
  if (!record.interpretation.length) return null;
  return (
    <section className="card mb-3 border-l-[3px] border-l-accent px-4 py-3">
      <h3 className="mb-1 font-semibold">{t("Interpretación")}</h3>
      <div className="selectable max-w-[82ch] space-y-1.5 leading-relaxed text-ink-2">
        {record.interpretation.map((t, i) => (
          <p key={i}>{t}</p>
        ))}
      </div>
    </section>
  );
}

interface Cut {
  threshold: number;
  tp: number;
  fp: number;
  tn: number;
  fn_: number;
}
/** Classification threshold evaluated live from the counts sent by the engine. */
function ThresholdPanel({ record }: { record: ResultRecord }) {
  const cuts = record.payload.thresholds as Cut[];
  const [cut, setCut] = useState<number>(record.payload.threshold ?? 0.5);
  useEffect(() => setCut(record.payload.threshold ?? 0.5), [record]);
  const c = cuts.reduce((a, b) => (Math.abs(b.threshold - cut) < Math.abs(a.threshold - cut) ? b : a));
  const ratio = (a: number, b: number) => (b > 0 ? a / b : null);
  const precision = ratio(c.tp, c.tp + c.fp), recall = ratio(c.tp, c.tp + c.fn_);
  const f1 = precision !== null && recall !== null && precision + recall > 0 ? (2 * precision * recall) / (precision + recall) : null;
  const total = c.tp + c.fp + c.tn + c.fn_;
  const metrics: [string, number | null][] = [[t("Precisión"), precision], [t("Sensibilidad (recall)"), recall], [t("Especificidad"), ratio(c.tn, c.tn + c.fp)], ["F1", f1], [t("Exactitud"), ratio(c.tp + c.tn, total)]];
  const cell = (label: string, v: number, good: boolean) => (
    <td className={cx("border border-line px-3 py-1.5 text-right", good ? "bg-ok-soft" : "bg-bad-soft")}>
      <span className="num text-[15px] font-semibold">{num(v, 0)}</span>
      <span className="block text-[11px] text-ink-2">{label}</span>
    </td>
  );
  return (
    <section className="card mb-3 p-3">
      <div className="mb-2 flex items-center gap-3">
        <h3 className="shrink-0 font-semibold">{t("Umbral de clasificación")}</h3>
        <Slider label={t("Umbral de clasificación")} min={0} max={1} step={0.01} value={cut} onChange={setCut} onCommit={() => patch(record.kind, { threshold: cut })} />
        <span className="num w-10 text-right text-[15px] font-semibold">{num(cut, 2)}</span>
      </div>
      <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
        <table className="border-collapse text-[12px]">
          <thead>
            <tr className="text-ink-3">
              <td />
              <th className="px-3 font-normal">{t("Predice «{}»", record.payload.positive)}</th>
              <th className="px-3 font-normal">{t("Predice lo contrario")}</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th className="pr-3 text-right font-normal text-ink-3">{t("Es «{}»", record.payload.positive)}</th>
              {cell(t("aciertos"), c.tp, true)}
              {cell(t("falsos negativos"), c.fn_, false)}
            </tr>
            <tr>
              <th className="pr-3 text-right font-normal text-ink-3">{t("No lo es")}</th>
              {cell(t("falsos positivos"), c.fp, false)}
              {cell(t("aciertos"), c.tn, true)}
            </tr>
          </tbody>
        </table>
        <dl className="grid flex-1 grid-cols-[repeat(auto-fit,minmax(110px,1fr))] gap-3">
          {metrics.map(([k, v]) => (
            <div key={k}>
              <dt className="text-[11px] text-ink-3">{k}</dt>
              <dd className="num text-[15px] font-semibold">{v === null ? "—" : pct(v, 1)}</dd>
            </div>
          ))}
        </dl>
      </div>
    </section>
  );
}

interface Output {
  name: string;
  label: string;
  threshold: number | null;
  goal: "higher" | "lower";
  undefined: number;
  quantiles: number[];
}
/** Share of the distribution above a value, interpolating its quantiles. */
export function shareAbove(q: number[], v: number): number {
  if (v <= q[0]) return v < q[0] ? 1 : 1 - q.filter((x) => x === q[0]).length / q.length;
  if (v >= q[q.length - 1]) return 0;
  let i = q.length - 1;
  while (q[i] > v) i--;
  return 1 - (i + (q[i + 1] > q[i] ? (v - q[i]) / (q[i + 1] - q[i]) : 0)) / (q.length - 1);
}
function RiskThresholds({ record }: { record: ResultRecord }) {
  const outputs = record.payload.outputs as Output[];
  const [at, setAt] = useState<Record<string, number>>({});
  useEffect(() => setAt({}), [record]);
  return (
    <section className="card mb-3 overflow-hidden">
      <h3 className="border-b border-line px-3 py-1.5 font-semibold">{t("Probabilidad de superar un umbral")}</h3>
      <table className="w-full text-left">
        <tbody>
          {outputs.map((o) => {
            const v = at[o.name] ?? o.threshold ?? 0;
            const above = shareAbove(o.quantiles, v) * (1 - o.undefined);
            return (
              <tr key={o.name} className="border-b border-line last:border-0">
                <th className="px-3 py-1 font-normal">{o.label}</th>
                <td className="w-40 py-1">
                  <NumberInput label={t("Umbral de {}", o.label)} value={v} onChange={(x) => setAt({ ...at, [o.name]: x ?? 0 })} />
                </td>
                <td className="num w-60 px-3 text-right">
                  P({o.name} &gt; {auto(v)}) = <b>{pct(above, 1)}</b>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </section>
  );
}

/** Holdout size of a forecast; the model is fitted again on release. */
function HoldoutPanel({ record }: { record: ResultRecord }) {
  const { n, holdout } = record.payload as { n: number; holdout: number };
  const [h, setH] = useState(holdout);
  useEffect(() => setH(holdout), [record]);
  const max = Math.max(1, Math.min(365, Math.floor(n / 3)));
  return (
    <section className="card mb-3 flex items-center gap-3 px-3 py-2">
      <span className="shrink-0 font-semibold">{t("Periodos reservados para validar")}</span>
      <Slider label={t("Periodos reservados")} min={0} max={max} step={1} value={h} onChange={setH} onCommit={() => h !== holdout && void run(record.kind, { holdout: h })} />
      <span className="num w-24 shrink-0 text-right">{t("{} de {}", num(h, 0), num(n, 0))}</span>
    </section>
  );
}

const Block = ({ record, section }: { record: ResultRecord; section: Section }) => (
  <>
    <ChartsGrid record={record} section={section} />
    {record.tables.filter((t) => t.section === section).map((t) => <TableView key={t.id} table={t} />)}
  </>
);

/** Notice of a result whose data have changed, with the way to update it. */
export function Stale({ id }: { id: string }) {
  const results = useStore((s) => s.results);
  const busy = useStore((s) => Boolean(s.job));
  const all = results.filter((r) => r.stale).map((r) => r.id);
  if (!all.includes(id)) return null;
  return (
    <div role="status" className="mb-3 flex items-center gap-2.5 rounded-lg border border-line bg-warn-soft px-3 py-2">
      <StatusIcon status="warn" />
      <span className="flex-1">{t("Desactualizado: los datos han cambiado después de este cálculo.")}</span>
      <Button icon={RefreshCw} disabled={busy} onClick={() => void recalculate([id])}>{t("Recalcular")}</Button>
      {all.length > 1 && <Button disabled={busy} onClick={() => void recalculate(all)}>{t("Recalcular todos ({})", all.length)}</Button>}
    </div>
  );
}

export function ResultView({ record }: { record: ResultRecord }) {
  const tab = useStore((s) => s.tab);
  const main = useMemo(() => record.tables.filter((t) => t.section === "summary"), [record]);
  const has = (s: Section) => record.charts.some((c) => c.section === s) || record.tables.some((t) => t.section === s);
  const none = <p className="card p-6 text-center text-ink-2">{t("Este análisis no tiene contenido en esta pestaña.")}</p>;
  return (
    <div className="p-3">
      <header className="mb-2 flex flex-wrap items-baseline gap-x-3">
        <h2 className="selectable text-[15px] font-semibold">{record.title}</h2>
        <p className="selectable text-ink-2">{record.subtitle}</p>
        <p className="num ml-auto text-[11px] text-ink-3">
          {record.dataset_name ? `${record.dataset_name} · ` : ""}{t("semilla {} · {} ms", record.seed, num(record.duration_ms, 0))}
        </p>
      </header>
      {record.filter && record.selected && (
        <p className="selectable -mt-1 mb-2 text-[12px] text-ink-2">
          {t("Selección: {}. Entran {} filas y salen {}.", record.filter, num(record.selected[0], 0), num(record.selected[1] - record.selected[0], 0))}
          <button type="button" className="ml-2 font-semibold text-accent hover:underline" onClick={() => rerun(record, {}, "")}>{t("Usar todas las filas")}</button>
        </p>
      )}
      <Stale id={record.id} />
      {tab !== "tablas" && <Kpis metrics={record.metrics} />}
      {(tab === "resumen" || tab === "modelo") && (
        <>
          <Assumptions record={record} />
          <Interpretation record={record} />
          {record.kind === "stats.outliers" && <Anomalies record={record} />}
          {record.equation && <Equation text={record.equation} />}
          <ChartsGrid record={record} section="summary" />
          {record.payload?.thresholds && <ThresholdPanel record={record} />}
          {record.kind === "risk.monte_carlo" && <RiskThresholds record={record} />}
          {main.slice(0, 2).map((t) => <TableView key={t.id} table={t} />)}
        </>
      )}
      {tab === "diagnosticos" && (
        <>
          <Assumptions record={record} all />
          {record.kind !== "stats.outliers" && <Anomalies record={record} />}
          <Block record={record} section="diagnostics" />
          {!has("diagnostics") && !record.assumptions.length && none}
        </>
      )}
      {tab === "tablas" && (record.tables.length ? record.tables.map((t) => <TableView key={t.id} table={t} />) : none)}
      {tab === "validacion" && (
        <>
          {record.kind === "models.forecast" && <HoldoutPanel record={record} />}
          {record.payload?.thresholds && <ThresholdPanel record={record} />}
          <Block record={record} section="validation" />
          {!has("validation") && !record.payload?.thresholds && record.kind !== "models.forecast" && none}
        </>
      )}
    </div>
  );
}

