import { ArrowDown, ArrowUp, Plus, Target, Trash2 } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button, Check, cx, Empty, IconButton, Labeled, MultiPick, NumberInput, Panel, Select, TextInput } from "../components/ui";
import { call } from "../lib/api";
import { localized, t } from "../lib/i18n";
import { CHART, complete, fieldOf, GOAL, isNumber, kindOfColumn, PIVOT, SENSITIVITY, statFor, sweepOf, type Entry, type Equation, type GroupField } from "../lib/business";
import { columnsOf } from "../lib/methods";
import { activeDataset, patch, useStore } from "../lib/store";
import type { DatasetInfo, Json } from "../lib/types";

type Pairs = [string, string][];

let STATS: Pairs, PERIODS: Pairs, SHOWS: Pairs, ORDERS: Pairs, KINDS: Pairs;
localized(() => {
  STATS = [["sum", t("Suma")], ["count", t("Recuento")], ["unique", t("Únicos")], ["mean", t("Media")], ["median", t("Mediana")], ["std", t("Desviación")], ["min", t("Mínimo")], ["max", t("Máximo")]];
  PERIODS = [["none", t("Cada fecha")], ["year", t("Año")], ["quarter", t("Trimestre")], ["month", t("Mes y año")], ["month_name", t("Mes")], ["weekday", t("Día de la semana")]];
  SHOWS = [["value", t("Valor")], ["row_percent", t("% de la fila")], ["column_percent", t("% de la columna")], ["total_percent", t("% del total")]];
  ORDERS = [["label", t("Por nombre")], ["descending", t("De mayor a menor")], ["ascending", t("De menor a mayor")]];
  KINDS = [["bar", t("Barras")], ["line", t("Líneas")], ["area", t("Área")], ["scatter", t("Dispersión")], ["bubble", t("Burbujas")], ["pie", t("Circular")], ["pareto", "Pareto"], ["box", t("Caja")], ["histogram", t("Histograma")], ["matrix", t("Matriz de dispersión")]];
});

const statsFor = (d: DatasetInfo | null, column: string) => (isNumber(kindOfColumn(d, column)) ? STATS : STATS.filter(([k]) => k === "count" || k === "unique"));

const swap = <T,>(list: T[], i: number, j: number) => list.map((v, k) => (k === i ? list[j] : k === j ? list[i] : v));

/** One column inside a zone, with what can be changed about it. */
function Chip({ name, first, last, onMove, onRemove, children }: { name: string; first: boolean; last: boolean; onMove: (by: number) => void; onRemove: () => void; children?: ReactNode }) {
  return (
    <li className="rounded-sm border border-line bg-surface">
      <div className="flex h-7 items-center gap-0.5 pl-2 pr-0.5">
        <span className="min-w-0 flex-1 truncate" title={name}>{name}</span>
        {!first && <IconButton size={12} icon={ArrowUp} label={t("Subir {}", name)} onClick={() => onMove(-1)} />}
        {!last && <IconButton size={12} icon={ArrowDown} label={t("Bajar {}", name)} onClick={() => onMove(1)} />}
        <IconButton size={12} icon={Trash2} label={t("Quitar {}", name)} onClick={onRemove} />
      </div>
      {children && <div className="space-y-1.5 px-2 pb-2">{children}</div>}
    </li>
  );
}

const Add = ({ label, names, onAdd }: { label: string; names: string[]; onAdd: (c: string) => void }) => (
  <Select label={label} value="" options={[["", label], ...names.map((n): [string, string] => [n, n])]} onChange={(v) => v && onAdd(v)} />
);

/** How the values of a column are put together: periods or intervals. */
function GroupBy({ field, dataset, onChange }: { field: GroupField; dataset: DatasetInfo | null; onChange: (f: GroupField) => void }) {
  const kind = kindOfColumn(dataset, field.column);
  if (kind === "date") return <Select label={t("Agrupar {}", field.column)} value={field.group} options={PERIODS} onChange={(group) => onChange({ ...field, group })} />;
  if (!isNumber(kind)) return null;
  return (
    <div className="flex items-center gap-2">
      <Select label={t("Agrupar {}", field.column)} value={field.group} options={[["none", t("Cada valor")], ["bins", t("Intervalos")]]} onChange={(group) => onChange({ ...field, group })} />
      {field.group === "bins" && <NumberInput optional label={t("Anchura de los intervalos")} placeholder={t("Anchura")} value={field.width} onChange={(width) => onChange({ ...field, width: width ?? null })} />}
    </div>
  );
}

function Zone({ title, fields, dataset, taken, onChange }: { title: string; fields: GroupField[]; dataset: DatasetInfo | null; taken: string[]; onChange: (f: GroupField[]) => void }) {
  return (
    <div>
      <span className="mb-1 block text-[11.5px] text-ink-2">{title}</span>
      <ul className="mb-1 space-y-1">
        {fields.map((f, i) => (
          <Chip key={f.column} name={f.column} first={i === 0} last={i === fields.length - 1} onMove={(by) => onChange(swap(fields, i, i + by))} onRemove={() => onChange(fields.filter((_, k) => k !== i))}>
            {["text", "boolean"].includes(kindOfColumn(dataset, f.column)) ? null : <GroupBy field={f} dataset={dataset} onChange={(g) => onChange(fields.map((x, k) => (k === i ? g : x)))} />}
          </Chip>
        ))}
      </ul>
      <Add label={t("Añadir a {}", title.toLowerCase())} names={columnsOf(dataset, "any").filter((c) => !taken.includes(c))} onAdd={(c) => onChange([...fields, fieldOf(dataset, c)])} />
    </div>
  );
}

function FilterValues({ dataset, column, value, onChange }: { dataset: DatasetInfo; column: string; value: string[]; onChange: (v: string[]) => void }) {
  const [levels, setLevels] = useState<string[] | null>(null);
  useEffect(() => {
    let live = true;
    call<[string[], number][]>("table_levels", { id: dataset.id, columns: [column] }).then((l) => {
      if (!live) return;
      const names = l.map(([v]) => v[0]);
      setLevels(names);
      if (!value.length) onChange(names);
    }, () => live && setLevels([]));
    return () => {
      live = false;
    };
  }, [dataset.id, column]);
  if (!levels) return null;
  return <MultiPick options={levels} value={value} onChange={onChange} max={130} />;
}

function Filters({ kind, filters, dataset }: { kind: string; filters: { column: string; values: string[] }[]; dataset: DatasetInfo | null }) {
  const set = (filters: Json[]) => patch(kind, { filters });
  return (
    <Panel title={t("Filtros")}>
      <ul className="mb-1 space-y-1">
        {dataset && filters.map((f, i) => (
          <Chip key={f.column} name={f.column} first last onMove={() => undefined} onRemove={() => set(filters.filter((_, k) => k !== i))}>
            <FilterValues dataset={dataset} column={f.column} value={f.values} onChange={(values) => {
              const now = (useStore.getState().drafts[kind]?.filters ?? []) as typeof filters;
              set(now.map((x) => (x.column === f.column ? { ...x, values } : x)));
            }} />
          </Chip>
        ))}
      </ul>
      <Add label={t("Filtrar por una columna")} names={columnsOf(dataset, "any").filter((c) => !filters.some((f) => f.column === c))} onAdd={(c) => set([...filters, { column: c, values: [] }])} />
    </Panel>
  );
}

export function PivotForm() {
  const p = useStore((s) => s.drafts[PIVOT]);
  const dataset = useStore(activeDataset);
  if (!p) return null;
  const set = (c: Json) => patch(PIVOT, c);
  const taken = [...p.rows, ...p.columns].map((f: GroupField) => f.column);
  const value = (i: number, c: Json) => set({ values: p.values.map((v: Json, k: number) => (k === i ? { ...v, ...c } : v)) });
  return (
    <>
      <Panel title={t("Tabla dinámica")}>
        <div className="space-y-3">
          <Zone title={t("Filas")} fields={p.rows} dataset={dataset} taken={taken} onChange={(rows) => set({ rows })} />
          <Zone title={t("Columnas")} fields={p.columns} dataset={dataset} taken={taken} onChange={(columns) => set({ columns })} />
          <div>
            <span className="mb-1 block text-[11.5px] text-ink-2">{t("Valores")}</span>
            <ul className="mb-1 space-y-1">
              {p.values.map((v: Json, i: number) => (
                <Chip key={i} name={v.column} first={i === 0} last={i === p.values.length - 1} onMove={(by) => set({ values: swap(p.values, i, i + by) })} onRemove={() => set({ values: p.values.filter((_: Json, k: number) => k !== i) })}>
                  <div className="flex gap-2">
                    <Select label={t("Resumen de {}", v.column)} value={v.stat} options={statsFor(dataset, v.column)} onChange={(stat) => value(i, { stat, show: stat === "sum" || stat === "count" ? v.show : "value" })} />
                    {(v.stat === "sum" || v.stat === "count") && <Select label={t("Mostrar {} como", v.column)} value={v.show} options={SHOWS} onChange={(show) => value(i, { show })} />}
                  </div>
                </Chip>
              ))}
            </ul>
            <Add label={t("Añadir a valores")} names={columnsOf(dataset, "any")} onAdd={(c) => set({ values: [...p.values, { column: c, stat: statFor(dataset, c, "sum"), show: "value" }] })} />
          </div>
          <Labeled label={t("Orden de las filas")}>
            <Select label={t("Orden de las filas")} value={p.order} options={ORDERS} onChange={(order) => set({ order })} />
          </Labeled>
          <Check checked={p.totals} onChange={(totals) => set({ totals })}>{t("Totales generales")}</Check>
          <Check checked={p.subtotals} disabled={p.rows.length < 2} onChange={(subtotals) => set({ subtotals })}>{t("Subtotales")}</Check>
        </div>
      </Panel>
      <Filters kind={PIVOT} filters={p.filters} dataset={dataset} />
    </>
  );
}

export function ChartForm() {
  const p = useStore((s) => s.drafts[CHART]);
  const dataset = useStore(activeDataset);
  if (!p) return null;
  const set = (c: Json) => patch(CHART, c);
  const kind: string = p.kind;
  const summary = ["bar", "line", "area", "pie", "pareto"].includes(kind);
  const points = kind === "scatter" || kind === "bubble";
  const whole = kind === "pie" || kind === "pareto";
  const all = columnsOf(dataset, "any"), numbers = columnsOf(dataset, "number");
  const pick = (names: string[]): Pairs => names.map((n) => [n, n]);
  const change = (next: string) => {
    const summed = ["bar", "line", "area", "pie", "pareto"].includes(next);
    let y = p.y as Json[];
    // What the new kind cannot draw is replaced by something it can.
    if (!summed) y = y.filter((m) => numbers.includes(m.column));
    if (next === "pie" || next === "pareto") y = y.slice(0, 1).map((m) => ({ ...m, stat: m.stat === "count" ? "count" : "sum", secondary: false, line: false }));
    if (next === "matrix" && y.length < 2) y = numbers.slice(0, 4).map((column) => ({ column, stat: "mean", secondary: false, line: false }));
    if (["scatter", "bubble", "box"].includes(next) && !y.length) y = numbers.slice(0, 1).map((column) => ({ column, stat: "mean", secondary: false, line: false }));
    let x = p.x as GroupField | null;
    if (["scatter", "bubble", "histogram"].includes(next) && !(x && numbers.includes(x.column))) {
      const other = numbers.find((n) => !y.some((m) => m.column === n)) ?? numbers[0];
      x = other ? { column: other, group: "none", width: null } : null;
    }
    // Boxes go one for each column or one for each category.
    if (next === "box" && x && (y.length > 1 || isNumber(kindOfColumn(dataset, x.column)))) x = null;
    if (!x && summed && all.length) x = fieldOf(dataset, all[0]);
    set({ kind: next, x, y, size: next === "bubble" ? (p.size ?? numbers.find((n) => n !== x?.column && !y.some((m) => m.column === n)) ?? numbers[0] ?? null) : p.size });
  };
  const measure = (i: number, c: Json) => set({ y: p.y.map((m: Json, k: number) => (k === i ? { ...m, ...c } : m)) });
  const xNames = ["scatter", "bubble", "histogram"].includes(kind) ? numbers : all;
  const xLabel = kind === "histogram" ? t("Columna") : points ? t("Eje horizontal") : t("Categorías o eje horizontal");
  return (
    <>
      <Panel title={t("Gráfico")}>
        <div className="space-y-3">
          <Labeled label={t("Tipo de gráfico")}>
            <Select label={t("Tipo de gráfico")} value={kind} options={KINDS} onChange={change} />
          </Labeled>
          {kind !== "matrix" && (
            <div className="space-y-1.5">
              <Labeled label={xLabel}>
                <Select label={xLabel} value={p.x?.column ?? ""} options={[...(kind === "box" ? [["", t("Ninguna")] as [string, string]] : []), ...pick(xNames)]} onChange={(c) => set({ x: c ? (points || kind === "histogram" ? { column: c, group: "none", width: null } : fieldOf(dataset, c)) : null })} />
              </Labeled>
              {p.x && (summary || kind === "box") && <GroupBy field={p.x} dataset={dataset} onChange={(x) => set({ x })} />}
            </div>
          )}
          {kind === "matrix" ? (
            <div>
              <span className="mb-1 block text-[11.5px] text-ink-2">{t("Columnas")}</span>
              <MultiPick options={numbers} value={p.y.map((m: Json) => m.column)} onChange={(v) => set({ y: v.map((column) => ({ column, stat: "mean", secondary: false, line: false })) })} />
            </div>
          ) : kind !== "histogram" && (
            <div>
              <span className="mb-1 block text-[11.5px] text-ink-2">{summary ? t("Valores") : t("Eje vertical")}</span>
              <ul className="mb-1 space-y-1">
                {p.y.map((m: Json, i: number) => (
                  <Chip key={i} name={m.column} first={i === 0} last={i === p.y.length - 1} onMove={(by) => set({ y: swap(p.y, i, i + by) })} onRemove={() => set({ y: p.y.filter((_: Json, k: number) => k !== i) })}>
                    {summary && (
                      <>
                        <Select label={t("Resumen de {}", m.column)} value={m.stat} options={statsFor(dataset, m.column).filter(([k]) => !whole || k === "sum" || k === "count")} onChange={(stat) => measure(i, { stat })} />
                        {!whole && !(kind === "bar" && p.horizontal) && (
                          <div className="flex gap-3">
                            <Check checked={m.secondary} onChange={(secondary) => measure(i, { secondary })}>{t("Eje secundario")}</Check>
                            {kind === "bar" && !m.secondary && <Check checked={m.line} onChange={(line) => measure(i, { line })}>{t("Como línea")}</Check>}
                          </div>
                        )}
                      </>
                    )}
                  </Chip>
                ))}
              </ul>
              {!(whole && p.y.length) && <Add label={t("Añadir columna")} names={(summary ? all : numbers).filter((c) => summary || !p.y.some((m: Json) => m.column === c))} onAdd={(c) => set({ y: [...p.y, { column: c, stat: statFor(dataset, c, "sum"), secondary: false, line: false }] })} />}
              {summary && !p.y.length && <p className="mt-1 text-[11px] text-ink-3">{t("Sin valores se cuentan las filas.")}</p>}
            </div>
          )}
          {!whole && kind !== "box" && (
            <Labeled label={t("Color según")}>
              <Select label={t("Color según")} value={p.group ?? ""} options={[["", t("Ninguna")], ...pick(all)]} onChange={(v) => set({ group: v || null })} />
            </Labeled>
          )}
          {kind === "bubble" && (
            <Labeled label={t("Tamaño según")}>
              <Select label={t("Tamaño según")} value={p.size ?? ""} options={pick(numbers)} onChange={(v) => set({ size: v || null })} />
            </Labeled>
          )}
          {points && (
            <>
              <Labeled label={t("Nombre de los puntos")}>
                <Select label={t("Nombre de los puntos")} value={p.label ?? ""} options={[["", t("Ninguna")], ...pick(all)]} onChange={(v) => set({ label: v || null })} />
              </Labeled>
              <Check checked={p.trend} onChange={(trend) => set({ trend })}>{t("Recta de tendencia")}</Check>
            </>
          )}
          {kind === "histogram" && (
            <Labeled label={t("Intervalos")}>
              <NumberInput optional integer min={2} max={200} label={t("Intervalos")} placeholder={t("Automático")} value={p.bins} onChange={(bins) => set({ bins: bins ?? null })} />
            </Labeled>
          )}
          {(kind === "bar" || kind === "line" || kind === "area") && (
            <Labeled label={t("Orden")}>
              <Select label={t("Orden")} value={p.order} options={ORDERS} onChange={(order) => set({ order })} />
            </Labeled>
          )}
          {(kind === "bar" || kind === "area") && <Check checked={p.stacked} onChange={(stacked) => set({ stacked })}>{t("Apilar las series")}</Check>}
          {kind === "bar" && <Check checked={p.horizontal} onChange={(horizontal) => set({ horizontal })}>{t("Barras horizontales")}</Check>}
          <Labeled label={t("Título propio")}>
            <TextInput label={t("Título propio")} placeholder={t("Automático")} value={p.title ?? ""} onChange={(v) => set({ title: v.trim() || null })} />
          </Labeled>
        </div>
      </Panel>
      <Filters kind={CHART} filters={p.filters} dataset={dataset} />
    </>
  );
}

// ------------------------------------------------------------- what if

/** Margin of a product: what the two tools start from when there is no model. */
const example = () => ({
  inputs: [{ name: "precio", value: 25 }, { name: "unidades", value: 2500 }, { name: "coste_unitario", value: 14 }, { name: "costes_fijos", value: 33000 }],
  equations: [{ name: "ingresos", expression: "precio * unidades" }, { name: "costes", expression: "costes_fijos + coste_unitario * unidades" }, { name: "beneficio", expression: "ingresos - costes" }],
});

function editModel(changes: Json, rename?: [string, string]) {
  const drafts = { ...useStore.getState().drafts };
  for (const k of [GOAL, SENSITIVITY]) {
    let d = { ...(drafts[k] ?? {}), ...changes };
    if (rename) {
      const as = (n: string) => (n === rename[0] ? rename[1] : n);
      d = { ...d, output: d.output && as(d.output), change: d.change && as(d.change), outputs: d.outputs?.map(as), row: d.row && { ...d.row, name: as(d.row.name) }, column: d.column && { ...d.column, name: as(d.column.name) } };
    }
    drafts[k] = complete(k, d);
  }
  useStore.setState({ drafts });
}

const Card = ({ title, hint, action, children }: { title: string; hint: string; action: ReactNode; children: ReactNode }) => (
  <section className="card mb-3 min-w-0 overflow-hidden">
    <header className="flex min-h-9 items-center gap-3 border-b border-line px-3 py-1">
      <h3 className="shrink-0 font-semibold">{title}</h3>
      <span className="truncate text-[11.5px] text-ink-3">{hint}</span>
      <span className="ml-auto">{action}</span>
    </header>
    {children}
  </section>
);

function free(base: string, taken: string[]): string {
  let i = 1;
  while (taken.includes(`${base}_${i}`)) i++;
  return `${base}_${i}`;
}

export function WhatIfEditor() {
  const kind = useStore((s) => s.kind.negocio)!;
  const p = useStore((s) => s.drafts[kind]);
  const functions = useStore((s) => s.catalog.functions);
  const inputs = (p?.inputs ?? []) as Entry[], equations = (p?.equations ?? []) as Equation[];
  const taken = [...inputs, ...equations].map((v) => v.name);
  const addInput = () => editModel({ inputs: [...inputs, { name: free("dato", taken), value: 0 }], equations });
  if (!inputs.length && !equations.length)
    return (
      <Empty icon={Target} title={t("Construye un modelo de cálculo")}>
        <p className="mb-3">{t("Escribe los datos con su valor actual y las ecuaciones que los combinan. Con el mismo modelo puedes buscar un objetivo y hacer tablas de sensibilidad.")}</p>
        <span className="flex justify-center gap-2">
          <Button variant="primary" onClick={() => editModel(example())}>{t("Abrir ejemplo de margen")}</Button>
          <Button icon={Plus} onClick={addInput}>{t("Empezar en blanco")}</Button>
        </span>
      </Empty>
    );
  const cell = "py-0.5";
  return (
    <div className="p-3">
      <Card title={t("1. Datos")} hint={t("Valores de partida del modelo")} action={<Button variant="ghost" icon={Plus} onClick={addInput}>{t("Dato")}</Button>}>
        <table className="w-full">
          <tbody>
            {inputs.map((e, i) => (
              <tr key={i} className="h-8 border-b border-line last:border-0">
                <td className={cx("w-52 pl-3", cell)}>
                  <TextInput label={t("Nombre del dato")} mono value={e.name} onChange={(name) => editModel({ equations, inputs: inputs.map((x, k) => (k === i ? { ...x, name } : x)) }, [e.name, name])} />
                </td>
                <td className="w-6 text-center text-ink-3">=</td>
                <td className={cx("w-44", cell)}>
                  <NumberInput label={t("Valor de {}", e.name)} value={e.value} onChange={(value) => editModel({ equations, inputs: inputs.map((x, k) => (k === i ? { ...x, value: value ?? 0 } : x)) })} />
                </td>
                <td />
                <td className="w-8 px-1">
                  <IconButton icon={Trash2} label={t("Quitar {}", e.name)} onClick={() => editModel({ equations, inputs: inputs.filter((_, k) => k !== i) })} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </Card>
      <Card title={t("2. Ecuaciones")} hint={t("En cualquier orden; el motor resuelve las dependencias")} action={<Button variant="ghost" icon={Plus} onClick={() => editModel({ inputs, equations: [...equations, { name: free("calculo", taken), expression: "" }] })}>{t("Ecuación")}</Button>}>
        <table className="w-full">
          <tbody>
            {equations.map((e, i) => (
              <tr key={i} className="h-8 border-b border-line last:border-0">
                <td className={cx("w-52 pl-3", cell)}>
                  <TextInput label={t("Nombre de la ecuación")} mono value={e.name} onChange={(name) => editModel({ inputs, equations: equations.map((x, k) => (k === i ? { ...x, name } : x)) }, [e.name, name])} />
                </td>
                <td className="w-6 text-center text-ink-3">=</td>
                <td className={cell}>
                  <TextInput label={t("Expresión de {}", e.name)} mono live value={e.expression} aria-invalid={!e.expression.trim()} onChange={(expression) => editModel({ inputs, equations: equations.map((x, k) => (k === i ? { ...x, expression } : x)) })} />
                </td>
                <td className="w-8 px-1">
                  <IconButton icon={Trash2} label={t("Quitar {}", e.name)} onClick={() => editModel({ inputs, equations: equations.filter((_, k) => k !== i) })} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <details className="border-t border-line">
          <summary className="px-3 py-1.5 text-ink-2 hover:text-ink">{t("Funciones disponibles")}</summary>
          <p className="num selectable flex flex-wrap gap-x-4 gap-y-1 px-3 pb-3 text-[11.5px] text-ink-2">
            {functions.map((f) => (
              <span key={f}>{f}</span>
            ))}
          </p>
        </details>
      </Card>
    </div>
  );
}

function SweepForm({ title, sweep, inputs, optional, onChange }: { title: string; sweep: Json | null; inputs: Entry[]; optional?: boolean; onChange: (s: Json | null) => void }) {
  const names = inputs.map((i): [string, string] => [i.name, i.name]);
  const number = (key: string, label: string, integer = false) => (
    <label className="text-[11px] text-ink-3">
      {label}
      <NumberInput label={`${title}: ${label}`} integer={integer} min={integer ? 2 : undefined} value={sweep![key]} onChange={(v) => v !== null && v !== undefined && onChange({ ...sweep, [key]: v })} />
    </label>
  );
  return (
    <div>
      <Labeled label={title}>
        <Select label={title} value={sweep?.name ?? ""} options={optional ? [["", t("Ninguno")], ...names] : names} onChange={(n) => onChange(n ? sweepOf(inputs.find((i) => i.name === n)!) : null)} />
      </Labeled>
      {sweep && (
        <div className="mt-1.5 grid grid-cols-3 gap-1.5">
          {number("from", t("Desde"))}
          {number("to", t("Hasta"))}
          {number("points", t("Valores"), true)}
        </div>
      )}
    </div>
  );
}

export function WhatIfInspector() {
  const kind = useStore((s) => s.kind.negocio)!;
  const p = useStore((s) => s.drafts[kind]);
  const inputs = (p?.inputs ?? []) as Entry[], equations = (p?.equations ?? []) as Equation[];
  if (!p || !inputs.length || !equations.length) return <p className="p-3 text-ink-2">{t("Añade al menos un dato y una ecuación en la pestaña Modelo.")}</p>;
  const names = (l: { name: string }[]) => l.map((i): [string, string] => [i.name, i.name]);
  const set = (c: Json) => patch(kind, c);
  if (kind === GOAL)
    return (
      <Panel title={t("Buscar objetivo")}>
        <div className="space-y-3">
          <Labeled label={t("Resultado")}>
            <Select label={t("Resultado")} value={p.output} options={names(equations)} onChange={(output) => set({ output })} />
          </Labeled>
          <Labeled label={t("Valor que debe alcanzar")}>
            <NumberInput label={t("Valor que debe alcanzar")} value={p.goal} onChange={(goal) => set({ goal: goal ?? 0 })} />
          </Labeled>
          <Labeled label={t("Cambiando")}>
            <Select label={t("Cambiando")} value={p.change} options={names(inputs)} onChange={(change) => set({ change, min: null, max: null })} />
          </Labeled>
          <div>
            <span className="mb-1 block text-[11.5px] text-ink-2">{t("Límites del dato")}</span>
            <div className="grid grid-cols-2 gap-1.5">
              <NumberInput optional label={t("Mínimo")} placeholder={t("Mínimo")} value={p.min} onChange={(min) => set({ min: min ?? null })} />
              <NumberInput optional label={t("Máximo")} placeholder={t("Máximo")} value={p.max} onChange={(max) => set({ max: max ?? null })} />
            </div>
          </div>
        </div>
      </Panel>
    );
  return (
    <Panel title={t("Tabla de sensibilidad")}>
      <div className="space-y-3">
        <div>
          <span className="mb-1 block text-[11.5px] text-ink-2">{t("Resultados")}</span>
          <MultiPick options={equations.map((e) => e.name)} value={p.outputs} onChange={(outputs) => set({ outputs })} max={120} />
        </div>
        <SweepForm title={t("Variable de las filas")} sweep={p.row} inputs={inputs.filter((i) => i.name !== p.column?.name)} onChange={(row) => set({ row })} />
        <SweepForm optional title={t("Variable de las columnas")} sweep={p.column} inputs={inputs.filter((i) => i.name !== p.row?.name)} onChange={(column) => set({ column })} />
      </div>
    </Panel>
  );
}
