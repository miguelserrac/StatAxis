import { ArrowDown, ArrowUp, Plus, Trash2, Undo2 } from "lucide-react";
import { useState } from "react";
import { parseNumber } from "../lib/format";
import { columnsOf } from "../lib/methods";
import { activeDataset, attempt, setRecipe, useStore } from "../lib/store";
import type { DatasetInfo, Json, TransformStep } from "../lib/types";
import { Button, IconButton, Labeled, MultiPick, Select, TextInput } from "./ui";

const OPS: [string, string][] = [
  ["filter", "Filtrar filas"], ["impute", "Imputar ausentes"], ["math", "Transformar columna"], ["derive", "Columna calculada"], ["cast", "Convertir tipo"],
  ["dedupe", "Quitar duplicados"], ["sort", "Ordenar"], ["rename", "Renombrar columna"], ["drop", "Quitar columnas"],
];
const COMPARISONS: [string, string][] = [["eq", "="], ["ne", "≠"], ["lt", "<"], ["le", "≤"], ["gt", ">"], ["ge", "≥"], ["contains", "contiene"], ["is_null", "está vacío"], ["not_null", "tiene valor"]];

function initial(op: string, d: DatasetInfo, column: string | null): Json {
  const c = column ?? d.columns[0]?.name ?? "";
  const n = columnsOf(d, "number");
  const numeric = column && n.includes(column) ? column : (n[0] ?? c);
  switch (op) {
    case "filter":
      return { column: c, cmp: "eq", value: "" };
    case "impute":
      return { column: c, method: "median", value: "" };
    case "math":
      return { column: numeric, function: "log", output: "" };
    case "derive":
      return { name: "", expression: "" };
    case "cast":
      return { column: c, to: "number" };
    case "dedupe":
      return { columns: [] };
    case "sort":
      return { column: c, descending: false };
    case "rename":
      return { from: c, to: "" };
    default:
      return { columns: column ? [column] : [] };
  }
}

/** Numbers are sent as numbers only when the column is numeric. */
function typed(d: DatasetInfo, column: string, value: string): string | number {
  const n = columnsOf(d, "number").includes(column) ? parseNumber(value) : null;
  return n ?? value;
}

function StepForm({ dataset, onAdd }: { dataset: DatasetInfo; onAdd: (s: TransformStep) => void }) {
  const column = useStore((s) => s.column);
  const [op, setOp] = useState("filter");
  const [f, setF] = useState<Json>(() => initial("filter", dataset, column));
  const set = (c: Json) => setF({ ...f, ...c });
  const all = columnsOf(dataset, "any").map((c): [string, string] => [c, c]);
  const numbers = columnsOf(dataset, "number").map((c): [string, string] => [c, c]);
  const needsValue = op === "filter" ? !["is_null", "not_null"].includes(f.cmp) : op === "impute" && f.method === "constant";
  const complete = op === "derive" ? f.name.trim() && f.expression.trim() : op === "rename" ? f.to.trim() : op === "drop" ? f.columns.length > 0 : true;
  const submit = () => {
    const s: Json = { ...f };
    if ("value" in s) s.value = needsValue ? typed(dataset, s.column, s.value) : null;
    if (op === "math") s.output = s.output.trim() || null;
    onAdd({ op, ...s });
    setF(initial(op, dataset, column));
  };
  return (
    <form
      className="flex flex-wrap items-end gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (complete) submit();
      }}
    >
      <Labeled label="Paso" className="w-40">
        <Select value={op} options={OPS} onChange={(v) => { setOp(v); setF(initial(v, dataset, column)); }} />
      </Labeled>
      {"column" in f && (
        <Labeled label="Columna" className="w-44">
          <Select value={f.column} options={op === "math" ? numbers : all} onChange={(v) => set({ column: v })} />
        </Labeled>
      )}
      {op === "filter" && (
        <Labeled label="Condición" className="w-28">
          <Select value={f.cmp} options={COMPARISONS} onChange={(v) => set({ cmp: v })} />
        </Labeled>
      )}
      {op === "impute" && (
        <Labeled label="Con" className="w-32">
          <Select value={f.method} options={[["mean", "Media"], ["median", "Mediana"], ["mode", "Moda"], ["constant", "Valor fijo"]]} onChange={(v) => set({ method: v })} />
        </Labeled>
      )}
      {needsValue && (
        <Labeled label="Valor" className="w-32">
          <TextInput live value={f.value} onChange={(v) => set({ value: v })} />
        </Labeled>
      )}
      {op === "math" && (
        <>
          <Labeled label="Función" className="w-36">
            <Select value={f.function} options={[["log", "Logaritmo"], ["sqrt", "Raíz cuadrada"], ["zscore", "Estandarizar (z)"], ["minmax", "Escalar 0 a 1"]]} onChange={(v) => set({ function: v })} />
          </Labeled>
          <Labeled label="Columna nueva" className="w-40">
            <TextInput live placeholder="Vacío: reemplaza" value={f.output} onChange={(v) => set({ output: v })} />
          </Labeled>
        </>
      )}
      {op === "derive" && (
        <>
          <Labeled label="Nombre" className="w-40">
            <TextInput live value={f.name} onChange={(v) => set({ name: v })} />
          </Labeled>
          <Labeled label="Expresión" className="min-w-52 flex-1">
            <TextInput live mono placeholder="ingresos - costes" value={f.expression} onChange={(v) => set({ expression: v })} />
          </Labeled>
        </>
      )}
      {op === "cast" && (
        <Labeled label="Tipo" className="w-32">
          <Select value={f.to} options={[["number", "Número"], ["integer", "Entero"], ["text", "Texto"], ["date", "Fecha"]]} onChange={(v) => set({ to: v })} />
        </Labeled>
      )}
      {op === "sort" && (
        <Labeled label="Sentido" className="w-32">
          <Select value={f.descending ? "d" : "a"} options={[["a", "Ascendente"], ["d", "Descendente"]]} onChange={(v) => set({ descending: v === "d" })} />
        </Labeled>
      )}
      {op === "rename" && (
        <>
          <Labeled label="Columna" className="w-44">
            <Select value={f.from} options={all} onChange={(v) => set({ from: v })} />
          </Labeled>
          <Labeled label="Nombre nuevo" className="w-44">
            <TextInput live value={f.to} onChange={(v) => set({ to: v })} />
          </Labeled>
        </>
      )}
      {"columns" in f && (
        <div className="w-64">
          <span className="mb-1 block text-[11.5px] text-ink-2">{op === "dedupe" ? "Comparar solo estas (ninguna: todas)" : "Columnas"}</span>
          <MultiPick options={all.map(([c]) => c)} value={f.columns} onChange={(v) => set({ columns: v })} max={84} />
        </div>
      )}
      <Button type="submit" variant="primary" icon={Plus} disabled={!complete}>
        Añadir
      </Button>
    </form>
  );
}

export function RecipePanel() {
  const d = useStore(activeDataset);
  if (!d) return <p className="p-4 text-ink-2">Selecciona un conjunto de datos para ver su receta.</p>;
  const apply = (r: TransformStep[]) => void attempt(() => setRecipe(d.id, r));
  const move = (i: number, by: number) => {
    const r = [...d.recipe];
    [r[i], r[i + by]] = [r[i + by], r[i]];
    apply(r);
  };
  return (
    <div className="h-full overflow-y-auto p-3">
      <StepForm key={d.id} dataset={d} onAdd={(s) => apply([...d.recipe, s])} />
      <div className="mt-3 flex items-center justify-between">
        <h3 className="font-semibold">Pasos aplicados a {d.name}</h3>
        {d.recipe.length > 0 && (
          <Button variant="ghost" icon={Undo2} onClick={() => apply(d.recipe.slice(0, -1))}>
            Deshacer el último
          </Button>
        )}
      </div>
      {d.recipe.length === 0 ? (
        <p className="mt-1 text-ink-2">Los datos se usan tal como están en el origen. Los pasos se guardan en el proyecto; el archivo no cambia.</p>
      ) : (
        <ol className="mt-1.5 divide-y divide-line rounded-md border border-line bg-surface">
          {d.steps.map((s, i) => (
            <li key={i} className="flex h-8 items-center gap-2 pl-3 pr-1">
              <span className="num w-5 text-ink-3">{i + 1}</span>
              <span className="min-w-0 flex-1 truncate">{s}</span>
              <IconButton icon={ArrowUp} label="Subir paso" disabled={i === 0} onClick={() => move(i, -1)} />
              <IconButton icon={ArrowDown} label="Bajar paso" disabled={i === d.steps.length - 1} onClick={() => move(i, 1)} />
              <IconButton icon={Trash2} label="Quitar paso" onClick={() => apply(d.recipe.filter((_, k) => k !== i))} />
            </li>
          ))}
        </ol>
      )}
    </div>
  );
}
