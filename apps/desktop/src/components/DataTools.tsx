import { ArrowDown, ArrowUp, Check as Tick, Plus, Trash2 } from "lucide-react";
import { Fragment, useEffect, useState, type ReactNode } from "react";
import { asError, call } from "../lib/api";
import { num, parseNumber } from "../lib/format";
import { localized, t } from "../lib/i18n";
import { firstOf } from "../lib/distributions";
import { columnsOf } from "../lib/methods";
import { activeDataset, attempt, createDesign, currentRecord, deriveColumn, editTable, freezeColumn, randomColumn, reshapeTable, saveColumns, toast, useStore } from "../lib/store";
import type { DatasetInfo } from "../lib/types";
import { DistributionEditor } from "./DistributionEditor";
import { columnRef, ConditionInput, fn, FormulaInput, FormulaPreview, literal } from "./FormulaInput";
import { Button, Check, cx, IconButton, Labeled, Modal, MultiPick, NumberInput, Select, Tabs, TextInput } from "./ui";

const close = () => useStore.setState({ dialog: null, target: null });
const pairs = (names: string[]): [string, string][] => names.map((n) => [n, n]);

/** Dialog that applies one change to the table and closes when it works. */
function Tool({ title, width, action, ready = true, onApply, extra, children }: { title: string; width?: number; action: string; ready?: boolean; onApply: () => Promise<unknown>; extra?: ReactNode; children: ReactNode }) {
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    if (!ready || busy) return;
    setBusy(true);
    const done = await attempt(async () => {
      await onApply();
      return true;
    });
    setBusy(false);
    if (done) close();
  };
  return (
    <Modal title={title} width={width} onClose={close} footer={<>{extra}<Button onClick={close}>{t("Cancelar")}</Button><Button variant="primary" disabled={!ready || busy} onClick={() => void submit()}>{action}</Button></>}>
      <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
        {children}
        <button type="submit" hidden />
      </form>
    </Modal>
  );
}

// ------------------------------------------------------ calculated columns

type Way = "formula" | "transform" | "recode" | "split" | "combine";
let WAYS: { id: Way; label: string }[];
let TRANSFORMS: [string, string][];
localized(() => {
  WAYS = [{ id: "formula", label: t("Fórmula") }, { id: "transform", label: t("Transformar") }, { id: "recode", label: t("Recodificar") }, { id: "split", label: t("Dividir") }, { id: "combine", label: t("Combinar") }];
  TRANSFORMS = [["log", t("Logaritmo natural")], ["log10", t("Logaritmo decimal")], ["sqrt", t("Raíz cuadrada")], ["root4", t("Raíz cuarta")], ["square", t("Cuadrado")], ["inverse", t("Inverso")], ["boxcox", "Box-Cox"], ["zscore", t("Estandarizar (z)")]];
});
interface Piece {
  name: string;
  expression: string;
}
interface Part {
  dataset: DatasetInfo;
  column: string;
  onChange: (p: Piece[]) => void;
}

function Transform({ dataset, column, onChange }: Part) {
  const names = columnsOf(dataset, "number");
  const [c, setC] = useState(names.includes(column) ? column : (names[0] ?? ""));
  const [how, setHow] = useState("log");
  const [lambda, setLambda] = useState<number | null>(null);
  const [note, setNote] = useState<{ text: string; bad?: boolean } | null>(null);
  useEffect(() => {
    if (how !== "boxcox" || !c) return setNote(null);
    let live = true;
    call<{ lambda: number; low: number; high: number }>("table_box_cox", { id: dataset.id, column: c }).then(
      (b) => {
        if (!live) return;
        setLambda(Number(b.lambda.toFixed(4)));
        setNote({ text: t("λ estimado por máxima verosimilitud: {} (IC 95 %: {} a {})", num(b.lambda, 4), num(b.low, 3), num(b.high, 3)) });
      },
      (e) => live && setNote({ text: asError(e).message, bad: true }),
    );
    return () => {
      live = false;
    };
  }, [how, c]);
  useEffect(() => {
    if (!c) return onChange([]);
    const x = columnRef(c);
    const made: Record<string, string> = {
      log: `log(${x})`, log10: `log10(${x})`, sqrt: fn("raiz", "sqrt", x), root4: fn("raiz4", "root4", x), square: `${x}^2`, inverse: `1/${x}`,
      boxcox: lambda === null ? "" : fn("boxcox", "boxcox", x, lambda), zscore: fn("estandarizar", "zscore", x),
    };
    onChange([{ name: `${c}_${how}`, expression: made[how] }]);
  }, [c, how, lambda]);
  return (
    <>
      <div className="grid grid-cols-3 gap-2">
        <Labeled label={t("Columna")}><Select value={c} options={pairs(names)} onChange={setC} /></Labeled>
        <Labeled label={t("Transformación")}><Select value={how} options={TRANSFORMS} onChange={setHow} /></Labeled>
        {how === "boxcox" && <Labeled label="λ"><NumberInput label="λ" value={lambda} onChange={setLambda} /></Labeled>}
      </div>
      {note && <p className={note.bad ? "text-bad" : "text-ink-2"}>{note.text}</p>}
    </>
  );
}

function Recode({ dataset, column, onChange }: Part) {
  const all = columnsOf(dataset, "any");
  const [first, setFirst] = useState(column || all[0] || "");
  const [second, setSecond] = useState("");
  const [levels, setLevels] = useState<[string[], number][]>([]);
  const [error, setError] = useState<string | null>(null);
  const [to, setTo] = useState<Record<string, string>>({});
  const [other, setOther] = useState("");
  const columns = second ? [first, second] : [first];
  useEffect(() => {
    let live = true;
    setLevels([]);
    setTo({});
    setError(null);
    if (first) call<[string[], number][]>("table_levels", { id: dataset.id, columns }).then((l) => live && setLevels(l), (e) => live && setError(asError(e).message));
    return () => {
      live = false;
    };
  }, [first, second]);
  const numeric = !second && columnsOf(dataset, "number").includes(first);
  useEffect(() => {
    const given = levels.map(([v]) => ({ v, to: (to[v.join("\n")] ?? "").trim() })).filter((x) => x.to);
    if (!given.length) return onChange([]);
    // The result is numeric when every value written is a number.
    const numbers = [...given.map((g) => g.to), ...(other.trim() ? [other] : [])].every((x) => parseNumber(x) !== null);
    const result = (x: string) => (numbers ? String(parseNumber(x)) : literal(x.trim()));
    const subject = second ? fn("concatenar", "concat", columnRef(first), literal("|"), columnRef(second)) : columnRef(first);
    const args = given.flatMap((g) => [numeric ? g.v[0] : literal(g.v.join("|")), result(g.to)]);
    onChange([{ name: `${columns.join("_")}_cod`, expression: fn("segun", "switch", subject, ...args, ...(other.trim() ? [result(other)] : [])) }]);
  }, [to, other, levels]);
  return (
    <>
      <div className="grid grid-cols-2 gap-2">
        <Labeled label={t("Columna")}><Select value={first} options={pairs(all)} onChange={setFirst} /></Labeled>
        <Labeled label={t("Segunda columna")}><Select value={second} options={[["", t("Ninguna")], ...pairs(all.filter((c) => c !== first))]} onChange={setSecond} /></Labeled>
      </div>
      {error && <p className="text-bad">{error}</p>}
      {levels.length > 0 && (
        <>
          <div className="max-h-60 overflow-y-auto rounded-md border border-line">
            <table className="w-full">
              <thead className="sticky top-0 bg-subtle text-left text-[11.5px] text-ink-2">
                <tr>{columns.map((c) => <th key={c} className="px-2 py-1 font-semibold">{c}</th>)}<th className="px-2 text-right font-semibold">{t("Filas")}</th><th className="w-40 px-2 font-semibold">{t("Valor nuevo")}</th></tr>
              </thead>
              <tbody>
                {levels.map(([v, n]) => {
                  const key = v.join("\n");
                  return (
                    <tr key={key} className="border-t border-line">
                      {v.map((x, i) => <td key={i} className="max-w-40 truncate px-2">{x}</td>)}
                      <td className="num px-2 text-right text-ink-3">{num(n, 0)}</td>
                      <td className="px-1 py-0.5"><input aria-label={t("Valor nuevo para {}", v.join(" · "))} className="field" value={to[key] ?? ""} onChange={(e) => setTo({ ...to, [key]: e.target.value })} /></td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <div className="flex items-end gap-2">
            <Button onClick={() => setTo(Object.fromEntries(levels.map(([v], i) => [v.join("\n"), String(i + 1)])))}>{t("Numerar 1, 2, 3…")}</Button>
            <Labeled label={t("Para los demás valores")} className="w-48"><TextInput live placeholder={t("Vacío")} value={other} onChange={setOther} /></Labeled>
          </div>
        </>
      )}
    </>
  );
}

function Split({ dataset, column, onChange }: Part) {
  const all = columnsOf(dataset, "any");
  const [c, setC] = useState(column || all[0] || "");
  const [mark, setMark] = useState("-");
  const [n, setN] = useState<number | null>(2);
  useEffect(() => {
    onChange(c && mark && n ? Array.from({ length: n }, (_, i) => ({ name: `${c}_${i + 1}`, expression: fn("parte", "split", columnRef(c), literal(mark), i + 1) })) : []);
  }, [c, mark, n]);
  return (
    <div className="grid grid-cols-3 gap-2">
      <Labeled label={t("Columna")}><Select value={c} options={pairs(all)} onChange={setC} /></Labeled>
      <Labeled label={t("Separador")}><TextInput live value={mark} onChange={setMark} /></Labeled>
      <Labeled label={t("Partes")}><NumberInput label={t("Partes")} integer min={2} max={12} value={n} onChange={setN} /></Labeled>
    </div>
  );
}

function Combine({ dataset, column, onChange }: Part) {
  const [list, setList] = useState<string[]>(column ? [column] : []);
  const [mark, setMark] = useState("-");
  useEffect(() => {
    const args = list.flatMap((c, i) => (i && mark ? [literal(mark), columnRef(c)] : [columnRef(c)]));
    onChange(list.length > 1 ? [{ name: list.join("_"), expression: fn("concatenar", "concat", ...args) }] : []);
  }, [list, mark]);
  return (
    <>
      <MultiPick options={columnsOf(dataset, "any")} value={list} onChange={setList} />
      <Labeled label={t("Separador")} className="w-40"><TextInput live value={mark} onChange={setMark} /></Labeled>
    </>
  );
}

function DeriveDialog({ dataset }: { dataset: DatasetInfo }) {
  const { target, column, way: first } = useStore.getState();
  const step = target ? dataset.recipe.find((s) => s.op === "derive" && s.name.trim() === target) : undefined;
  const [way, setWay] = useState<Way>(step ? "formula" : first);
  const [name, setName] = useState(target ?? "");
  const [typed, setTyped] = useState(Boolean(step));
  const [pieces, setPieces] = useState<Piece[]>([{ name: "", expression: step?.expression ?? "" }]);
  const [values, setValues] = useState(false);
  const many = pieces.length > 1;
  const taken = new Set(dataset.columns.map((c) => c.name));
  const free = (n: string) => {
    let out = n;
    for (let i = 2; taken.has(out); i++) out = `${n}_${i}`;
    return out;
  };
  const named = many ? pieces.map((p) => ({ ...p, name: free(p.name) })) : pieces.map((p) => ({ ...p, name: typed || !p.name ? name.trim() : free(p.name) }));
  const ready = named.length > 0 && named.every((p) => p.name && p.expression.trim());
  const part = { dataset, column: column ?? "", onChange: setPieces };
  return (
    <Tool
      title={step ? t("Fórmula de {}", target!) : t("Columna nueva")}
      width={600}
      action={step ? t("Guardar fórmula") : t("Crear columna")}
      ready={ready}
      onApply={async () => {
        for (const p of named) {
          await deriveColumn(dataset.id, p.name, p.expression);
          if (values) await freezeColumn(dataset.id, p.name);
        }
      }}
    >
      {!step && <div className="-mt-2 h-8 border-b border-line"><Tabs label={t("Forma de crear la columna")} tabs={WAYS} value={way} onChange={(w) => { setWay(w); setPieces(w === "formula" ? [{ name: "", expression: named[0]?.expression ?? "" }] : []); }} /></div>}
      {way === "transform" && <Transform {...part} />}
      {way === "recode" && <Recode {...part} />}
      {way === "split" && <Split {...part} />}
      {way === "combine" && <Combine {...part} />}
      {!step && !many && <Labeled label={t("Nombre")} className="w-60"><TextInput live value={typed || way === "formula" ? name : (named[0]?.name ?? "")} onChange={(v) => { setName(v); setTyped(v !== ""); }} /></Labeled>}
      {way === "formula" ? (
        <FormulaInput dataset={dataset} exclude={target ?? undefined} label={t("Fórmula")} placeholder={t("si(peso > 10; \"alto\"; \"bajo\")")} value={pieces[0]?.expression ?? ""} onChange={(expression) => setPieces([{ name: "", expression }])} />
      ) : (
        named.map((p) => p.expression && <p key={p.name} className="num selectable max-h-16 overflow-y-auto break-words rounded-sm bg-subtle px-2 py-1 text-[11.5px]">{many ? `${p.name} = ` : ""}{p.expression}</p>)
      )}
      <FormulaPreview dataset={dataset} name={step ? target : null} expression={pieces[0]?.expression ?? ""} />
      {!step && <Check checked={values} onChange={setValues}>{t("Guardar como valores, sin fórmula")}</Check>}
    </Tool>
  );
}

// ---------------------------------------------------------- order and rows

function SortDialog({ dataset }: { dataset: DatasetInfo }) {
  const all = columnsOf(dataset, "any");
  const [keys, setKeys] = useState([{ column: useStore.getState().column ?? all[0], descending: false }]);
  const set = (i: number, c: object) => setKeys(keys.map((k, j) => (j === i ? { ...k, ...c } : k)));
  return (
    <Tool title={t("Ordenar filas")} width={480} action={t("Ordenar")} onApply={() => editTable(dataset.id, [{ op: "sort", keys }])}>
      <ol className="space-y-1.5">
        {keys.map((k, i) => (
          <li key={i} className="flex items-center gap-1.5">
            <span className="w-16 shrink-0 text-ink-2">{i ? t("y luego por") : t("Por")}</span>
            <Select label={t("Columna")} value={k.column} options={pairs(all)} onChange={(column) => set(i, { column })} />
            <Button icon={k.descending ? ArrowDown : ArrowUp} className="w-32" onClick={() => set(i, { descending: !k.descending })}>{k.descending ? t("Descendente") : t("Ascendente")}</Button>
            <IconButton icon={Trash2} label={t("Quitar")} disabled={keys.length < 2} onClick={() => setKeys(keys.filter((_, j) => j !== i))} />
          </li>
        ))}
      </ol>
      <Button icon={Plus} disabled={keys.length >= all.length} onClick={() => setKeys([...keys, { column: all.find((c) => !keys.some((k) => k.column === c)) ?? all[0], descending: false }])}>{t("Añadir columna")}</Button>
      <p className="text-ink-3">{t("Los valores ausentes quedan al final.")}</p>
    </Tool>
  );
}

function FilterDialog({ dataset }: { dataset: DatasetInfo }) {
  const [condition, setCondition] = useState("");
  const [copy, setCopy] = useState(true);
  return (
    <Tool title={t("Filtrar filas")} width={620} action={copy ? t("Crear tabla") : t("Quitar las demás filas")} ready={Boolean(condition.trim())} onApply={() => (copy ? reshapeTable(dataset.id, { op: "copy", condition }) : editTable(dataset.id, [{ op: "keep", condition }]))}>
      <ConditionInput dataset={dataset} value={condition} onChange={setCondition} />
      <Check checked={copy} onChange={setCopy}>{t("Copiar las filas elegidas a una tabla nueva")}</Check>
      <p className="text-ink-3">{t("Para excluir filas de un solo análisis, usa la selección de filas de su configuración.")}</p>
    </Tool>
  );
}

function DedupeDialog({ dataset }: { dataset: DatasetInfo }) {
  const [columns, setColumns] = useState<string[]>([]);
  return (
    <Tool
      title={t("Quitar duplicados")}
      width={420}
      action={t("Quitar duplicados")}
      onApply={async () => {
        const d = await editTable(dataset.id, [{ op: "dedupe", columns }]);
        toast({ tone: "ok", text: d.rows === dataset.rows ? t("No había filas repetidas.") : t("Filas repetidas quitadas: {}.", num(dataset.rows - d.rows, 0)) });
      }}
    >
      <p className="text-ink-2">{t("Se conserva la primera fila de cada combinación. Sin columnas elegidas se comparan todas.")}</p>
      <MultiPick options={columnsOf(dataset, "any")} value={columns} onChange={setColumns} />
    </Tool>
  );
}

function FindDialog({ dataset }: { dataset: DatasetInfo }) {
  const [search, setSearch] = useState({ text: "", whole: false, match_case: false, columns: [] as string[] });
  const [with_, setWith] = useState("");
  const [found, setFound] = useState<{ cells: [number, number][]; total: number } | null>(null);
  const [at, setAt] = useState(0);
  const set = (c: object) => setSearch({ ...search, ...c });
  const key = JSON.stringify(search);
  const show = (cells: [number, number][], i: number) => {
    setAt(i);
    if (cells[i]) useStore.setState({ jump: { row: cells[i][0], column: cells[i][1], id: dataset.id } });
  };
  useEffect(() => {
    if (!search.text) return setFound(null);
    let live = true;
    const timer = setTimeout(() => void attempt(async () => {
      const f = await call<{ cells: [number, number][]; total: number }>("table_find", { id: dataset.id, search });
      if (!live) return;
      setFound(f);
      show(f.cells, 0);
    }), 200);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [key, dataset.revision]);
  const n = found?.cells.length ?? 0;
  const next = (by: number) => n && show(found!.cells, (at + by + n) % n);
  return (
    <Modal title={t("Buscar y reemplazar")} width={440} onClose={close} footer={
      <>
        <Button disabled={!n} onClick={() => next(-1)}>{t("Anterior")}</Button>
        <Button disabled={!n} onClick={() => next(1)}>{t("Siguiente")}</Button>
        <Button variant="primary" disabled={!n} onClick={() => void attempt(async () => {
          const total = found!.total;
          await editTable(dataset.id, [{ op: "replace", search, with: with_ }]);
          toast({ tone: "ok", text: t("Celdas revisadas: {}.", num(total, 0)), hint: t("Puedes deshacerlo con Ctrl+Z.") });
        })}>{t("Reemplazar todo")}</Button>
      </>
    }>
      <div className="space-y-3">
        <Labeled label={t("Buscar")}><TextInput live data-autofocus value={search.text} onChange={(text) => set({ text })} onKeyUp={(e) => e.key === "Enter" && next(1)} /></Labeled>
        <Labeled label={t("Reemplazar por")}><TextInput live value={with_} onChange={setWith} /></Labeled>
        <Labeled label={t("En")}><Select value={search.columns[0] ?? ""} options={[["", t("Todas las columnas")], ...pairs(columnsOf(dataset, "any"))]} onChange={(c) => set({ columns: c ? [c] : [] })} /></Labeled>
        <Check checked={search.whole} onChange={(whole) => set({ whole })}>{t("Celda completa")}</Check>
        <Check checked={search.match_case} onChange={(match_case) => set({ match_case })}>{t("Distinguir mayúsculas")}</Check>
        <p role="status" className="num min-h-5 text-ink-2">{found ? (found.total ? t("Resultado {} de {}", num(at + 1, 0), num(found.total, 0)) : t("No aparece en la tabla.")) : ""}</p>
        <p className="text-ink-3">{t("Las columnas calculadas no se reemplazan.")}</p>
      </div>
    </Modal>
  );
}

function ReshapeDialog({ dataset }: { dataset: DatasetInfo }) {
  const all = columnsOf(dataset, "any");
  const text = all.filter((c) => !columnsOf(dataset, "number").includes(c));
  const [way, setWay] = useState<"stack" | "unstack">("stack");
  const [columns, setColumns] = useState<string[]>([]);
  const [keep, setKeep] = useState<string[]>([]);
  const [label, setLabel] = useState(text[0] ?? all[0]);
  const [value, setValue] = useState(columnsOf(dataset, "number")[0] ?? all[0]);
  const [names, setNames] = useState({ value: "", label: "" });
  const ready = way === "stack" ? columns.length > 1 : label !== value;
  const others = all.filter((c) => (way === "stack" ? !columns.includes(c) : c !== label && c !== value));
  const kept = keep.filter((c) => others.includes(c));
  return (
    <Tool title={t("Apilar o desapilar")} width={560} action={t("Crear tabla")} ready={ready} onApply={() => reshapeTable(dataset.id, way === "stack" ? { op: "stack", columns, keep: kept, ...names } : { op: "unstack", label, value, keep: kept })}>
      <div className="-mt-2 h-8 border-b border-line"><Tabs label={t("Operación")} tabs={[{ id: "stack", label: t("Apilar columnas") }, { id: "unstack", label: t("Desapilar una columna") }]} value={way} onChange={setWay} /></div>
      {way === "stack" ? (
        <>
          <div>
            <span className="mb-1 block text-[11.5px] text-ink-2">{t("Columnas que se ponen una debajo de otra")}</span>
            <MultiPick options={all} value={columns} onChange={setColumns} />
          </div>
          <div className="grid grid-cols-2 gap-2">
            <Labeled label={t("Nombre de los valores")}><TextInput live placeholder={t("valor")} value={names.value} onChange={(v) => setNames({ ...names, value: v })} /></Labeled>
            <Labeled label={t("Nombre del identificador")}><TextInput live placeholder={t("columna")} value={names.label} onChange={(v) => setNames({ ...names, label: v })} /></Labeled>
          </div>
        </>
      ) : (
        <div className="grid grid-cols-2 gap-2">
          <Labeled label={t("Una columna por cada valor de")}><Select value={label} options={pairs(all)} onChange={setLabel} /></Labeled>
          <Labeled label={t("Con los datos de")}><Select value={value} options={pairs(all)} onChange={setValue} /></Labeled>
        </div>
      )}
      <div>
        <span className="mb-1 block text-[11.5px] text-ink-2">{t("Columnas que identifican cada fila (opcional)")}</span>
        <MultiPick options={others} value={kept} onChange={setKeep} max={120} />
      </div>
    </Tool>
  );
}

// ------------------------------------------- random values and experiments

function RandomDialog({ dataset }: { dataset: DatasetInfo }) {
  const taken = new Set(dataset.columns.map((c) => c.name));
  const first = () => {
    for (let i = 1; ; i++) if (!taken.has(`${t("aleatoria")}_${i}`)) return `${t("aleatoria")}_${i}`;
  };
  const [name, setName] = useState(first);
  const [distribution, setDistribution] = useState(() => firstOf("normal"));
  const [seed, setSeed] = useState<number | null>(useStore.getState().project.seed);
  return (
    <Tool title={t("Columna aleatoria")} width={420} action={t("Crear columna")} ready={Boolean(name.trim()) && seed !== null} onApply={() => randomColumn(dataset.id, name.trim(), distribution, seed!)}>
      <div className="grid grid-cols-2 gap-2">
        <Labeled label={t("Nombre")}><TextInput live data-autofocus value={name} onChange={setName} /></Labeled>
        <Labeled label={t("Semilla aleatoria")}><NumberInput integer min={0} value={seed} onChange={setSeed} /></Labeled>
      </div>
      <DistributionEditor value={distribution} onChange={setDistribution} />
      <p className="text-ink-3">{t("Un valor por fila. La misma semilla da siempre los mismos números.")}</p>
    </Tool>
  );
}

interface Preview {
  runs: number;
  factors: string[];
  orders: string[];
  p_values: (number | null)[][];
  best: number | null;
  notes: [string, string][];
  options: number[];
}
type Layout = "factorial" | "fraction" | "plackett_burman" | "central_composite" | "box_behnken" | "mixture" | "taguchi" | "d_optimal";
/** Kinds of design with what they are for. */
const LAYOUTS = (): [Layout, string, string][] => [
  ["factorial", t("Factorial completo"), t("Todas las combinaciones de los niveles.")],
  ["fraction", t("Dos niveles, completo o fraccionario"), t("Una parte del factorial de dos niveles, para estudiar varios factores con pocas corridas.")],
  ["plackett_burman", t("Cribado de Plackett-Burman"), t("Descubre los factores importantes entre muchos, con muy pocas corridas.")],
  ["central_composite", t("Central compuesto"), t("Ajusta una superficie curva para encontrar el óptimo.")],
  ["box_behnken", t("Box-Behnken"), t("Superficie curva con tres niveles y sin corridas en las esquinas.")],
  ["mixture", t("Mezclas"), t("Los factores son componentes cuya suma es fija.")],
  ["taguchi", t("Taguchi (matriz ortogonal)"), t("Diseño robusto con factores a 2, 3 o 5 niveles.")],
  ["d_optimal", t("D-óptimo"), t("Elige las corridas que mejor estiman un modelo, con el número que quieras.")],
];
const CENTERS: Partial<Record<Layout, number>> = { fraction: 0, plackett_burman: 0, central_composite: 5, box_behnken: 3 };

function DesignDialog() {
  const [layout, setLayout] = useState<Layout>("factorial");
  const [factors, setFactors] = useState([{ name: "", levels: "" }, { name: "", levels: "" }]);
  const [name, setName] = useState("");
  const [response, setResponse] = useState("");
  const [replicates, setReplicates] = useState<number | null>(1);
  const [orders, setOrders] = useState<number | null>(3);
  const [seed, setSeed] = useState<number | null>(useStore.getState().project.seed);
  const [runs, setRuns] = useState<number | null>(null);
  const [centers, setCenters] = useState<number | null>(0);
  const [axial, setAxial] = useState("rotatable");
  const [lattice, setLattice] = useState("2");
  const [inner, setInner] = useState(true);
  const [total, setTotal] = useState<number | null>(100);
  const [model, setModel] = useState("quadratic");
  const [chosen, setChosen] = useState<number | null>(null);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const set = (i: number, c: object) => setFactors(factors.map((f, j) => (j === i ? { ...f, ...c } : f)));
  const written = factors.filter((f) => f.name.trim() || f.levels.trim());
  const mixture = layout === "mixture", most = layout === "factorial" ? 12 : 31;
  // A number of runs only makes sense for the factors it was chosen for.
  useEffect(() => setRuns(null), [layout, written.length]);
  const own: Record<Layout, object> = {
    factorial: {}, fraction: { runs, centers: centers ?? 0 }, plackett_burman: { runs, centers: centers ?? 0 }, central_composite: { axial, centers: centers ?? 0 }, box_behnken: { centers: centers ?? 0 },
    mixture: { degree: lattice === "centroid" ? null : Number(lattice), inner, total: total ?? 100 }, taguchi: { runs }, d_optimal: { order: model, runs },
  };
  const spec = {
    factors: written.map((f) => ({ name: f.name.trim(), levels: f.levels.split(";").map((l) => l.trim()).filter(Boolean) })), layout: { type: layout, ...own[layout] },
    replicates: replicates ?? 1, orders: orders ?? 1, seed: seed ?? 0, response: response.trim() || null, order_name: t("orden"),
  };
  const complete = spec.factors.length > (layout === "factorial" ? 0 : 1) && spec.factors.every((f) => f.name && (mixture || f.levels.length > 1));
  const key = JSON.stringify(spec);
  useEffect(() => {
    setError(null);
    if (!complete) return setPreview(null);
    let live = true;
    const timer = setTimeout(() => {
      call<Preview>("design_preview", { spec }).then((p) => live && setPreview(p), (e) => {
        if (!live) return;
        setPreview(null);
        setError(asError(e).message);
      });
    }, 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [key]);
  const order = chosen !== null && preview && chosen < preview.orders.length ? chosen : (preview?.best ?? 0);
  return (
    <Tool title={t("Diseño de experimentos")} width={640} action={t("Crear tabla")} ready={complete && Boolean(preview)} onApply={() => createDesign({ ...spec, sort_by: order + 1 }, name.trim())}>
      <Labeled label={t("Tipo de diseño")} help={LAYOUTS().find((l) => l[0] === layout)![2]}>
        <Select label={t("Tipo de diseño")} value={layout} options={LAYOUTS().map(([k, l]): [string, string] => [k, l])} onChange={(v) => { setLayout(v as Layout); setCenters(CENTERS[v as Layout] ?? 0); }} />
      </Labeled>
      <table className="w-full">
        <thead className="text-left text-[11.5px] text-ink-2">
          <tr><th className="w-44 pb-1 font-normal">{mixture ? t("Componente") : t("Factor")}</th><th className="pb-1 pl-1.5 font-normal">{mixture ? t("Cantidad mínima (vacía: cero)") : ["factorial", "taguchi", "d_optimal"].includes(layout) ? t("Niveles, separados por punto y coma") : t("Nivel bajo y nivel alto, separados por punto y coma")}</th><th className="w-8" /></tr>
        </thead>
        <tbody>
          {factors.map((f, i) => (
            <tr key={i}>
              <td className="py-0.5"><TextInput live label={t("Nombre del factor {}", i + 1)} placeholder={i ? t("temperatura") : t("material")} value={f.name} onChange={(v) => set(i, { name: v })} /></td>
              <td className="py-0.5 pl-1.5"><TextInput live label={t("Niveles del factor {}", i + 1)} placeholder={mixture ? "0" : ["factorial", "taguchi", "d_optimal"].includes(layout) ? (i ? "20; 40; 60" : "A; B") : "20; 60"} value={f.levels} onChange={(v) => set(i, { levels: v })} /></td>
              <td className="pl-1"><IconButton icon={Trash2} label={t("Quitar")} disabled={factors.length < 2} onClick={() => setFactors(factors.filter((_, j) => j !== i))} /></td>
            </tr>
          ))}
        </tbody>
      </table>
      <Button icon={Plus} disabled={factors.length >= most} onClick={() => setFactors([...factors, { name: "", levels: "" }])}>{mixture ? t("Añadir componente") : t("Añadir factor")}</Button>
      <div className="grid grid-cols-3 gap-2">
        {["fraction", "plackett_burman", "taguchi"].includes(layout) && (
          <Labeled label={t("Corridas")}><Select label={t("Corridas")} value={String(runs ?? "")} options={[["", t("Automático")], ...[...new Set([...(preview?.options ?? []), ...(runs ? [runs] : [])])].map((n): [string, string] => [String(n), String(n)])]} onChange={(v) => setRuns(v ? Number(v) : null)} /></Labeled>
        )}
        {layout === "d_optimal" && (
          <>
            <Labeled label={t("Modelo")}><Select label={t("Modelo")} value={model} options={[["linear", t("Lineal")], ["interactions", t("Con interacciones")], ["quadratic", t("Cuadrático completo")]]} onChange={setModel} /></Labeled>
            <Labeled label={t("Corridas")}><NumberInput integer optional min={2} max={500} placeholder={t("Automático")} value={runs} onChange={setRuns} /></Labeled>
          </>
        )}
        {layout === "central_composite" && (
          <Labeled label={t("Puntos axiales")}><Select label={t("Puntos axiales")} value={axial} options={[["rotatable", t("Girable")], ["orthogonal", t("Ortogonal")], ["face", t("En las caras")], ["inscribed", t("Inscrito en los niveles")]]} onChange={setAxial} /></Labeled>
        )}
        {CENTERS[layout] !== undefined && <Labeled label={t("Puntos centrales")}><NumberInput integer min={0} max={50} value={centers} onChange={setCenters} /></Labeled>}
        {mixture && (
          <>
            <Labeled label={t("Tipo de mezcla")}><Select label={t("Tipo de mezcla")} value={lattice} options={[["1", t("Retículo de grado {}", 1)], ["2", t("Retículo de grado {}", 2)], ["3", t("Retículo de grado {}", 3)], ["centroid", t("Centroides")]]} onChange={setLattice} /></Labeled>
            <Labeled label={t("Total de la mezcla")}><NumberInput min={0} value={total} onChange={setTotal} /></Labeled>
            <div className="self-end pb-1.5"><Check checked={inner} onChange={setInner}>{t("Puntos interiores")}</Check></div>
          </>
        )}
        <Labeled label={t("Réplicas")}><NumberInput integer min={1} max={1000} value={replicates} onChange={setReplicates} /></Labeled>
        <Labeled label={t("Órdenes aleatorios")}><NumberInput integer min={1} max={20} value={orders} onChange={setOrders} /></Labeled>
        <Labeled label={t("Semilla aleatoria")}><NumberInput integer min={0} value={seed} onChange={setSeed} /></Labeled>
        <Labeled label={t("Respuestas (columnas vacías)")}><TextInput live placeholder={t("pureza; coste")} value={response} onChange={setResponse} /></Labeled>
        <Labeled label={t("Nombre de la tabla")} className="col-span-2"><TextInput live placeholder={t("Diseño de experimento")} value={name} onChange={setName} /></Labeled>
      </div>
      {error && <p className="rounded-sm bg-bad-soft px-3 py-2 text-bad">{error}</p>}
      {preview && (
        <section>
          <p className="mb-1.5"><b className="num">{t("{} corridas", num(preview.runs, 0))}</b> · {t("La tabla se ordena por el orden elegido.")}</p>
          {preview.notes.length > 0 && (
            <dl className="mb-2.5 grid grid-cols-[max-content_minmax(0,1fr)] gap-x-3 gap-y-0.5 rounded-md border border-line bg-subtle px-3 py-2">
              {preview.notes.map(([k, v]) => <Fragment key={k}><dt className="text-ink-2">{k}</dt><dd className="max-h-24 overflow-y-auto break-words">{v}</dd></Fragment>)}
            </dl>
          )}
          {preview.p_values.length > 0 ? (
            <>
              <div className="overflow-x-auto rounded-md border border-line">
                <table className="w-full text-right">
                  <thead className="bg-subtle text-[11.5px] text-ink-2">
                    <tr><th className="px-2 py-1 text-left font-semibold">{t("Orden")}</th>{preview.factors.map((f) => <th key={f} className="px-2 font-semibold">{f}</th>)}<th className="w-24" /></tr>
                  </thead>
                  <tbody>
                    {preview.orders.map((o, k) => (
                      <tr key={o} className={cx("border-t border-line", k === order && "bg-accent-soft")}>
                        <th className="px-2 py-1 text-left font-normal"><label className="flex items-center gap-2"><input type="radio" name="order" className="accent-[var(--accent)]" checked={k === order} onChange={() => setChosen(k)} />{o}</label></th>
                        {preview.p_values[k].map((p, i) => <td key={i} className={cx("num px-2", p !== null && p <= 0.3 && "text-bad")}>{p === null ? "—" : num(p, 4)}</td>)}
                        <td className="px-2 text-[11.5px] text-ink-2">{k === preview.best && <span className="inline-flex items-center gap-1"><Tick size={12} aria-hidden />{t("Mejor")}</span>}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              <p className="mt-1.5 text-ink-3">{t("Valores p de cada factor sobre el orden de ejecución. Por encima de 0,3 el orden no está relacionado con el factor.")}</p>
            </>
          ) : (
            <>
              <Select label={t("Orden")} value={String(order)} options={preview.orders.map((o, k): [string, string] => [String(k), o])} onChange={(v) => setChosen(Number(v))} />
              <p className="mt-1.5 text-ink-3">{t("Con tan pocas corridas no se puede comprobar el equilibrio de los órdenes.")}</p>
            </>
          )}
        </section>
      )}
    </Tool>
  );
}

// --------------------------------------------------------- columns of results

function SaveColumnsDialog() {
  const record = useStore(currentRecord);
  const [list, setList] = useState<[string, string][] | null>(null);
  const [chosen, setChosen] = useState<string[]>([]);
  useEffect(() => {
    if (record) void attempt(async () => {
      const l = await call<[string, string][]>("result_savable", { id: record.id });
      setList(l);
      setChosen(l.map(([k]) => k));
    });
  }, [record?.id]);
  if (!record || !list) return null;
  if (!list.length) return <Modal title={t("Guardar en la tabla")} width={420} onClose={close} footer={<Button onClick={close}>{t("Cerrar")}</Button>}><p>{t("Este análisis no genera columnas. Ejecuta una regresión para guardar residuos, predichos, leverage y distancia de Cook.")}</p></Modal>;
  return (
    <Tool title={t("Guardar en la tabla")} width={420} action={t("Guardar columnas")} ready={chosen.length > 0} onApply={() => saveColumns(record.id, chosen)}>
      <p className="text-ink-2">{t("Se añaden a «{}». Las filas que el análisis no usó quedan vacías.", record.dataset_name ?? "")}</p>
      <div className="space-y-1.5">
        {list.map(([k, l]) => (
          <Check key={k} checked={chosen.includes(k)} onChange={(on) => setChosen(on ? [...chosen, k] : chosen.filter((x) => x !== k))}>{l}</Check>
        ))}
      </div>
    </Tool>
  );
}

export function DataTools() {
  const dialog = useStore((s) => s.dialog);
  const dataset = useStore(activeDataset);
  if (dialog === "save_columns") return <SaveColumnsDialog />;
  if (dialog === "design") return <DesignDialog />;
  if (!dataset || dataset.error) return null;
  switch (dialog) {
    case "derive": return <DeriveDialog dataset={dataset} />;
    case "sort": return <SortDialog dataset={dataset} />;
    case "filter": return <FilterDialog dataset={dataset} />;
    case "dedupe": return <DedupeDialog dataset={dataset} />;
    case "find": return <FindDialog dataset={dataset} />;
    case "random": return <RandomDialog dataset={dataset} />;
    case "reshape": return <ReshapeDialog dataset={dataset} />;
    default: return null;
  }
}
