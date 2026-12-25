import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { t } from "../lib/i18n";
import { call } from "../lib/api";
import { editable, num, parseNumber, quoted } from "../lib/format";
import { COMPARABLE, columnsOf, KIND_LABEL, METHODS, type Field } from "../lib/methods";
import { activeDataset, patch, useStore } from "../lib/store";
import type { ColumnProfile, DatasetInfo, Json } from "../lib/types";
import { DistributionEditor } from "./DistributionEditor";
import { Button, Check, cx, IconButton, Labeled, MultiPick, NumberInput, Select, Slider, TextInput } from "./ui";

/** Terms of a formula, split at the plus signs outside parentheses and quotes. */
function termsOf(right: string): string[] {
  const out = [""];
  let depth = 0, quote = false;
  for (const c of right) {
    if (c === "`") quote = !quote;
    if (!quote) depth += c === "(" ? 1 : c === ")" ? -1 : 0;
    if (c === "+" && !depth && !quote) out.push("");
    else out[out.length - 1] += c;
  }
  return out.map((s) => s.trim()).filter(Boolean);
}
/** Adds the squares or the products of the numeric predictors already written. */
function extended(formula: string, numeric: string[], what: "squares" | "products"): string {
  const at = formula.indexOf("~");
  if (at < 0) return formula;
  const terms = termsOf(formula.slice(at + 1));
  const plain = terms.filter((x) => numeric.map(quoted).includes(x));
  const made = what === "squares" ? plain.map((x) => `I(${x}^2)`) : plain.flatMap((a, i) => plain.slice(i + 1).map((b) => `${a}:${b}`));
  const squash = (s: string) => s.replace(/\s+/g, "");
  const present = new Set(terms.map(squash));
  return `${formula.slice(0, at).trim()} ~ ${[...terms, ...made.filter((m) => !present.has(squash(m)) && !present.has(m.split(":").reverse().join(":")))].join(" + ")}`;
}

function FormulaField({ value, dataset, onChange }: { value: string; dataset: DatasetInfo | null; onChange: (v: string) => void }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const insert = (name: string, numeric: boolean) => {
    const text = quoted(name);
    const el = ref.current!;
    const [a, b] = [el.selectionStart, el.selectionEnd];
    const before = value.slice(0, a);
    // The first column written is the response; the others are added as predictors.
    const glue = !before.trim() ? "" : !value.includes("~") ? " ~ " : /[~+:*(\-]\s*$/.test(before) ? "" : " + ";
    const piece = glue + (numeric || !before.includes("~") ? text : `C(${text})`);
    onChange(before + piece + value.slice(b));
    requestAnimationFrame(() => {
      el.focus();
      el.setSelectionRange(a + piece.length, a + piece.length);
    });
  };
  return (
    <>
      <textarea ref={ref} aria-label={t("Fórmula")} rows={3} spellCheck={false} className="field num text-[12px]" placeholder={t("y ~ x1 + x2 + x1:x2 + C(grupo)")} value={value} onChange={(e) => onChange(e.target.value)} />
      <div className="mt-1.5 flex max-h-28 flex-wrap gap-1 overflow-y-auto">
        {dataset?.columns.map((c) => (
          <button key={c.name} type="button" className="max-w-full truncate rounded-sm border border-line bg-subtle px-1.5 py-px text-[11.5px] hover:border-line-strong hover:bg-hover" title={t("Insertar en la fórmula")} onClick={() => insert(c.name, c.kind === "number" || c.kind === "integer")}>
            {c.name}
          </button>
        ))}
      </div>
      <div className="mt-1.5 flex gap-1.5">
        <Button disabled={!value.includes("~")} title={t("Añade el cuadrado de cada variable numérica de la fórmula")} onClick={() => onChange(extended(value, columnsOf(dataset, "number"), "squares"))}>{t("+ Cuadrados")}</Button>
        <Button disabled={!value.includes("~")} title={t("Añade el producto de cada par de variables numéricas de la fórmula")} onClick={() => onChange(extended(value, columnsOf(dataset, "number"), "products"))}>{t("+ Interacciones")}</Button>
      </div>
      <p className="mt-1.5 text-[11px] leading-snug text-ink-3">
        {t("a:b interacción, C(x) categórica, I(x^2) y log(x) transformaciones, - 1 sin constante.")}</p>
    </>
  );
}

function Levels({ params, dataset, value, onChange }: { params: Json; dataset: DatasetInfo | null; value: string[]; onChange: (v: string[]) => void }) {
  const [levels, setLevels] = useState<string[]>([]);
  useEffect(() => {
    let live = true;
    setLevels([]);
    if (dataset && params.group)
      call<ColumnProfile[]>("dataset_profile", { id: dataset.id }).then((p) => live && setLevels(p.find((c) => c.name === params.group && c.kind === "text")?.bin_labels ?? []), () => undefined);
    return () => {
      live = false;
    };
  }, [dataset?.id, params.group]);
  if (levels.length < 3) return <p className="text-[11.5px] text-ink-3">{t("El factor no tiene más de dos niveles.")}</p>;
  return <MultiPick options={levels} value={value} onChange={(v) => onChange(v.slice(-2))} max={120} />;
}

/** Interactions of two of the columns. */
const pairs = (names: string[]) => names.flatMap((a, i) => names.slice(i + 1).map((b) => `${a}:${b}`));

/** One of the values that a column takes; the first one until another is chosen. */
function Level({ columns, prefer, none, dataset, label, value, onChange }: { columns: string[]; prefer?: RegExp; none?: string; dataset: DatasetInfo | null; label: string; value: string | null; onChange: (v: string | null) => void }) {
  const found = useLevels(dataset, columns);
  const levels = useMemo(() => together(found), [found]);
  const known = value !== null && levels.includes(value);
  useEffect(() => {
    if (levels.length && !known && (none === undefined || value !== null)) onChange(none !== undefined ? null : (levels.find((l) => prefer?.test(l)) ?? levels[0]));
  }, [levels, known]);
  if (none !== undefined) return <Select label={label} value={known ? value : ""} options={[["", none], ...levels.map((l): [string, string] => [l, l])]} onChange={(v) => onChange(v || null)} />;
  return <Select label={label} value={known ? value : (levels[0] ?? "")} options={levels.map((l): [string, string] => [l, l])} onChange={onChange} />;
}

/** Values that each column takes, by column. */
function useLevels(dataset: DatasetInfo | null, columns: string[]): Record<string, string[]> {
  const [levels, setLevels] = useState<Record<string, string[]>>({});
  const key = JSON.stringify(columns);
  useEffect(() => {
    let live = true;
    setLevels({});
    if (dataset) Promise.all(columns.map((c) => call<[string[], number][]>("table_levels", { id: dataset.id, columns: [c] }).then((l): [string, string[]] => [c, l.map(([v]) => v[0])]))).then((l) => live && setLevels(Object.fromEntries(l)), () => undefined);
    return () => {
      live = false;
    };
  }, [dataset?.id, key]);
  return levels;
}
/** Values of several columns, without repeats and in order. */
const together = (levels: Record<string, string[]>) =>
  [...new Set(Object.values(levels).flat())].sort((a, b) => (Number.isFinite(Number(a)) && Number.isFinite(Number(b)) ? Number(a) - Number(b) : a < b ? -1 : 1));

/** Values of some columns, put in order with the arrows. */
function Ranking({ columns, dataset, value, onChange }: { columns: string[]; dataset: DatasetInfo | null; value: string[]; onChange: (v: string[]) => void }) {
  const levels = together(useLevels(dataset, columns));
  const list = [...value.filter((v) => levels.includes(v)), ...levels.filter((l) => !value.includes(l))];
  const swap = (i: number) => onChange(list.map((v, k) => (k === i ? list[i + 1] : k === i + 1 ? list[i] : v)));
  return (
    <ol className="divide-y divide-line rounded-sm border border-line-strong bg-surface">
      {list.map((l, i) => (
        <li key={l} className="flex items-center gap-1 px-2 py-0.5">
          <span className="num w-5 text-ink-3">{i + 1}</span>
          <span className="min-w-0 flex-1 truncate" title={l}>{l}</span>
          <IconButton icon={ArrowUp} size={13} label={t("Subir {}", l)} disabled={i === 0} onClick={() => swap(i - 1)} />
          <IconButton icon={ArrowDown} size={13} label={t("Bajar {}", l)} disabled={i === list.length - 1} onClick={() => swap(i)} />
        </li>
      ))}
    </ol>
  );
}
/** Covariates that a model takes as categories, and as numbers. */
function split(params: Json, dataset: DatasetInfo | null): { categories: string[]; numbers: string[] } {
  const numeric = columnsOf(dataset, "number");
  const isNumber = (c: string) => numeric.includes(c) && !params.categorical?.includes(c);
  const all = (params.covariates ?? []) as string[];
  return { categories: all.filter((c) => !isNumber(c)), numbers: all.filter(isNumber) };
}

/** Level with which the others of each categorical covariate are compared. */
function References({ categories, dataset, value, onChange }: { categories: string[]; dataset: DatasetInfo | null; value: Record<string, string>; onChange: (v: Json) => void }) {
  const levels = useLevels(dataset, categories);
  return (
    <div className="space-y-1.5">
      {categories.map((c) => (
        <div key={c} className="grid grid-cols-2 items-center gap-1.5">
          <span className="truncate" title={c}>{c}</span>
          <Select label={t("Nivel de referencia de {}", c)} value={levels[c]?.includes(value[c]) ? value[c] : (levels[c]?.[0] ?? "")} options={(levels[c] ?? []).map((l): [string, string] => [l, l])} onChange={(l) => onChange({ ...value, [c]: l })} />
        </div>
      ))}
    </div>
  );
}

const CHANGES = (): [string, string][] => [["none", t("Sin transformar")], ["arrhenius_celsius", t("Arrhenius (°C)")], ["arrhenius_kelvin", t("Arrhenius (K)")], ["arrhenius_fahrenheit", t("Arrhenius (°F)")], ["inverse_power", t("Potencia inversa")]];

/** How each numeric covariate acts on life. */
function Changes({ params, dataset, value, onChange }: { params: Json; dataset: DatasetInfo | null; value: Record<string, string>; onChange: (v: Json) => void }) {
  return (
    <div className="space-y-1.5">
      {split(params, dataset).numbers.map((c) => (
        <div key={c} className="grid grid-cols-2 items-center gap-1.5">
          <span className="truncate" title={c}>{c}</span>
          <Select label={t("Transformación de {}", c)} value={value[c] ?? "none"} options={CHANGES()} onChange={(v) => onChange({ ...value, [c]: v })} />
        </div>
      ))}
    </div>
  );
}

interface Profile { name: string; values: Record<string, number | string> }

/** Values of the covariates at which a model predicts. */
function Profiles({ params, dataset, value, naming, onChange }: { params: Json; dataset: DatasetInfo | null; value: Profile[]; naming: (n: number) => string; onChange: (v: Profile[]) => void }) {
  const { categories, numbers } = split(params, dataset);
  const levels = useLevels(dataset, categories);
  const set = (i: number, c: Partial<Profile>) => onChange(value.map((p, j) => (j === i ? { ...p, ...c } : p)));
  const put = (i: number, column: string, v: number | string | null) => {
    const { [column]: _, ...rest } = value[i].values;
    set(i, { values: v === null || v === "" ? rest : { ...rest, [column]: v } });
  };
  return (
    <div className="space-y-2">
      {value.map((p, i) => (
        <div key={i} className="space-y-1.5 rounded-sm border border-line bg-subtle p-2">
          <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-1.5">
            <TextInput label={t("Nombre")} value={p.name} onChange={(name) => set(i, { name })} />
            <IconButton icon={Trash2} label={t("Quitar")} onClick={() => onChange(value.filter((_, j) => j !== i))} />
          </div>
          <div className="grid grid-cols-2 gap-1.5">
            {(params.covariates as string[]).map((c) => (
              <Labeled key={c} label={c}>
                {numbers.includes(c)
                  ? <NumberInput optional label={`${p.name}: ${c}`} placeholder={t("media")} value={typeof p.values[c] === "number" ? (p.values[c] as number) : null} onChange={(v) => put(i, c, v)} />
                  : <Select label={`${p.name}: ${c}`} value={levels[c]?.includes(String(p.values[c])) ? String(p.values[c]) : ""} options={[["", t("referencia")], ...(levels[c] ?? []).map((l): [string, string] => [l, l])]} onChange={(v) => put(i, c, v)} />}
              </Labeled>
            ))}
          </div>
        </div>
      ))}
      <Button icon={Plus} disabled={!params.covariates?.length || value.length >= 12} onClick={() => onChange([...value, { name: naming(value.length + 1), values: value.length ? value[value.length - 1].values : {} }])}>{t("Añadir")}</Button>
    </div>
  );
}

function OrderField({ value, onChange }: { value: Json | null; onChange: (v: Json | null) => void }) {
  const o = value ?? { p: 1, d: 1, q: 1, sp: 0, sd: 0, sq: 0, period: 0 };
  const cell = (k: string, label: string, max: number) => (
    <label key={k} className="text-center text-[11px] text-ink-3">
      {label}
      <NumberInput value={o[k]} integer min={0} max={max} onChange={(v) => onChange({ ...o, [k]: v ?? 0 })} />
    </label>
  );
  return (
    <>
      <Check checked={!value} onChange={(on) => onChange(on ? null : o)}>{t("Buscar los mejores órdenes")}</Check>
      {value && (
        <>
          <div className="mt-2 grid grid-cols-3 gap-1.5">
            {cell("p", "p", 5)}
            {cell("d", "d", 2)}
            {cell("q", "q", 5)}
            {cell("sp", "P", 2)}
            {cell("sd", "D", 1)}
            {cell("sq", "Q", 2)}
          </div>
          <div className="mt-1.5">{cell("period", t("Periodo estacional"), 366)}</div>
        </>
      )}
    </>
  );
}

/** Multiple choice whose options have a name of their own. */
function Choices({ options, value, onChange }: { options: [string, string][]; value: string[]; onChange: (v: string[]) => void }) {
  const label = (id: string) => options.find(([o]) => o === id)?.[1] ?? id;
  const id = (l: string) => options.find(([, o]) => o === l)?.[0] ?? l;
  return <MultiPick options={options.map(([, l]) => l)} value={value.map(label)} onChange={(v) => onChange(v.map(id))} />;
}

/** Effects of a factorial model; those switched off leave it. */
function Effects({ params, value, onChange }: { params: Json; value: string[]; onChange: (v: string[]) => void }) {
  const factors = (params.factors as string[]).filter((f) => f !== params.split);
  const all: string[][] = factors.map((f) => [f]);
  for (let order = 2; order <= params.order; order++) all.push(...all.filter((e) => e.length === order - 1).flatMap((e) => factors.slice(factors.indexOf(e[e.length - 1]) + 1).map((f) => [...e, f])));
  if (!all.length) return <p className="text-[11.5px] text-ink-3">{t("Elige antes los factores.")}</p>;
  const out = value.map((e) => e.split(":"));
  return (
    <div className="max-h-44 space-y-1 overflow-y-auto rounded-sm border border-line-strong bg-surface px-2 py-1.5">
      {all.map((e) => {
        const name = e.join(":");
        const inherited = out.some((o) => o.length < e.length && o.every((f) => e.includes(f)));
        return (
          <Check key={name} disabled={inherited} checked={!inherited && !value.includes(name)} onChange={(on) => onChange(on ? value.filter((v) => v !== name) : [...value, name])}>
            {e.join(" \u00d7 ")}
          </Check>
        );
      })}
    </div>
  );
}

/** Results of the project that can be compared as models. */
function Results({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  const results = useStore((s) => s.results).filter((r) => COMPARABLE.includes(r.kind));
  if (results.length < 2) return <p className="text-[11.5px] text-ink-3">{t("Hacen falta dos modelos. Ejecuta uno, pulsa «Conservar» en la cinta y ejecuta otro.")}</p>;
  return (
    <div className="max-h-72 space-y-1.5 overflow-y-auto rounded-sm border border-line-strong bg-surface px-2 py-1.5">
      {results.map((r) => (
        <label key={r.id} className="flex items-start gap-2">
          <input type="checkbox" className="mt-0.5 h-3.5 w-3.5 shrink-0 accent-[var(--accent)]" checked={value.includes(r.id)} onChange={(e) => onChange(e.target.checked ? [...value, r.id] : value.filter((v) => v !== r.id))} />
          <span className="min-w-0">
            <span className="block truncate" title={r.title}>{r.title}</span>
            <span className="block truncate text-[11px] text-ink-3" title={r.subtitle}>{`${KIND_LABEL[r.kind]} · ${r.subtitle}`}</span>
          </span>
        </label>
      ))}
    </div>
  );
}

interface Goal { column: string; goal: string; low: number | null; target: number | null; high: number | null; weight: number; importance: number }

/** Responses with what is wanted from each one. */
function Goals({ dataset, factors, value, onChange }: { dataset: DatasetInfo | null; factors: string[]; value: Goal[]; onChange: (v: Goal[]) => void }) {
  const names = columnsOf(dataset, "number").filter((c) => !factors.includes(c));
  const free = names.filter((n) => !value.some((g) => g.column === n));
  const set = (i: number, c: Partial<Goal>) => onChange(value.map((g, j) => (j === i ? { ...g, ...c } : g)));
  return (
    <div className="space-y-2">
      {value.map((g, i) => (
        <div key={i} className="space-y-1.5 rounded-sm border border-line bg-subtle p-2">
          <div className="grid grid-cols-[minmax(0,1fr)_84px_auto] items-center gap-1.5">
            <Select label={t("Respuesta")} value={g.column} options={names.filter((n) => n === g.column || free.includes(n)).map((n): [string, string] => [n, n])} onChange={(column) => set(i, { column, low: null, target: null, high: null })} />
            <Select label={t("Objetivo")} value={g.goal} options={[["max", t("Máximo")], ["min", t("Mínimo")], ["target", t("Un valor")]]} onChange={(goal) => set(i, { goal })} />
            <IconButton icon={Trash2} label={t("Quitar")} disabled={value.length < 2} onClick={() => onChange(value.filter((_, j) => j !== i))} />
          </div>
          <div className={cx("grid gap-1.5", g.goal === "target" ? "grid-cols-3" : "grid-cols-2")}>
            <Labeled label={t("Desde")}><NumberInput optional label={t("Desde")} placeholder={t("mínimo")} value={g.low} onChange={(low) => set(i, { low })} /></Labeled>
            {g.goal === "target" && <Labeled label={t("Valor")}><NumberInput optional label={t("Valor")} placeholder={t("centro")} value={g.target} onChange={(target) => set(i, { target })} /></Labeled>}
            <Labeled label={t("Hasta")}><NumberInput optional label={t("Hasta")} placeholder={t("máximo")} value={g.high} onChange={(high) => set(i, { high })} /></Labeled>
          </div>
          <div className="grid grid-cols-2 gap-1.5">
            <Labeled label={t("Exigencia")}><NumberInput label={t("Exigencia")} min={0.1} max={10} value={g.weight} onChange={(v) => set(i, { weight: v ?? 1 })} /></Labeled>
            <Labeled label={t("Importancia")}><NumberInput label={t("Importancia")} min={0.1} max={10} value={g.importance} onChange={(v) => set(i, { importance: v ?? 1 })} /></Labeled>
          </div>
        </div>
      ))}
      <Button icon={Plus} disabled={!free.length || value.length >= 12} onClick={() => onChange([...value, { column: free[0], goal: "max", low: null, target: null, high: null, weight: 1, importance: 1 }])}>{t("Añadir respuesta")}</Button>
    </div>
  );
}

function ListField({ value, onChange, numbers, placeholder, label }: { value: (number | string)[]; onChange: (v: (number | string)[]) => void; numbers: boolean; placeholder?: string; label: string }) {
  if (numbers)
    return (
      <TextInput
        mono
        label={label}
        placeholder={placeholder}
        value={value.map((v) => num(Number(v), Number.isInteger(v) ? 0 : 2)).join("; ")}
        onChange={(t) => onChange(t.split(/[;\s]+/).map(parseNumber).filter((v): v is number => v !== null && v >= 2).map(Math.round))}
      />
    );
  return <textarea aria-label={label} rows={3} spellCheck={false} className="field num text-[12px]" placeholder={placeholder} value={value.join("\n")} onChange={(e) => onChange(e.target.value.split("\n"))} onBlur={() => onChange(value.filter((v) => String(v).trim()))} />;
}

export function FieldInput({ kind, field: f, params, dataset }: { kind: string; field: Field; params: Json; dataset: DatasetInfo | null }) {
  const value = params[f.key];
  const set = (v: unknown) => {
    const changes: Json = { [f.key]: v };
    // Effects and factors that no longer make sense go away with the change.
    if (f.key === "response" && params.factors?.includes(v)) changes.factors = params.factors.filter((x: string) => x !== v);
    const factors = (changes.factors ?? params.factors) as string[] | undefined;
    for (const k of ["excluded", "swapped"]) if (factors && params[k] && f.key !== k) changes[k] = params[k].filter((e: string) => e.split(":").every((x) => factors.includes(x)));
    if (factors && params.controls) changes.controls = Object.fromEntries(Object.entries((changes.controls ?? params.controls) as Json).filter(([c]) => factors.includes(c)));
    // What was said of a column that leaves goes with it.
    if (f.key === "columns" && params.reversed) changes.reversed = params.reversed.filter((c: string) => (v as string[]).includes(c));
    if (f.key === "test" && METHODS[kind].adapt) Object.assign(changes, METHODS[kind].adapt({ ...params, ...changes }, dataset));
    // What was said of a covariate that leaves the model goes with it.
    if (f.key === "covariates" || f.key === "strata") {
      const covariates = (changes.covariates ?? params.covariates ?? []) as string[];
      const usable = [...covariates, ...((changes.strata ?? params.strata ?? []) as string[])];
      if (params.interactions) changes.interactions = params.interactions.filter((e: string) => pairs(usable).includes(e));
      if (params.profiles) changes.profiles = params.profiles.map((p: Profile) => ({ ...p, values: Object.fromEntries(Object.entries(p.values).filter(([c]) => covariates.includes(c))) }));
      for (const k of ["categorical", "time_varying"]) if (params[k]) changes[k] = params[k].filter((c: string) => covariates.includes(c));
      for (const k of ["references", "changes"]) if (params[k]) changes[k] = Object.fromEntries(Object.entries(params[k]).filter(([c]) => covariates.includes(c)));
    }
    if (f.key === "categorical") {
      const turned = (c: string) => (v as string[]).includes(c) !== Boolean(params.categorical?.includes(c));
      if (params.profiles) changes.profiles = params.profiles.map((p: Profile) => ({ ...p, values: Object.fromEntries(Object.entries(p.values).filter(([c]) => !turned(c))) }));
      for (const k of ["references", "changes"]) if (params[k]) changes[k] = Object.fromEntries(Object.entries(params[k]).filter(([c]) => !turned(c)));
    }
    patch(kind, changes);
  };
  if (f.type === "toggle")
    return (
      <div>
        <Check checked={Boolean(value)} onChange={set}>
          {f.label}
        </Check>
        {f.help && <span className="mt-0.5 block pl-[22px] text-[11px] leading-snug text-ink-3">{f.help}</span>}
      </div>
    );
  if (f.key === "categorical" && !columnsOf(dataset, "number").some((c) => params[f.from!]?.includes(c))) return null;
  // Every factor of a design is a category; of the covariates, only some.
  const referred: string[] = f.type !== "references" ? [] : f.key === "controls" ? (params.factors ?? []) : split(params, dataset).categories;
  if ((f.type === "references" && !referred.length) || (f.type === "changes" && !split(params, dataset).numbers.length)) return null;
  const input = () => {
    switch (f.type) {
      case "column": {
        const names = columnsOf(dataset, f.accept ?? "any").map((c): [string, string] => [c, c]);
        return <Select label={f.label} value={value ?? ""} options={f.optional ? [["", f.placeholder ?? t("Ninguna")], ...names] : names} onChange={(v) => set(v || null)} />;
      }
      case "columns":
        return <MultiPick options={f.from ? columnsOf(dataset, f.accept ?? "any").filter((c) => params[f.from!]?.includes(c)) : columnsOf(dataset, f.accept ?? "any")} value={(value ?? []).filter((v: string) => !f.from || (params[f.from] ?? []).includes(v))} onChange={set} />;
      case "select":
        return <Select label={f.label} value={String(value)} options={f.options!} onChange={(v) => set(f.numeric ? Number(v) : v)} />;
      case "number":
        return (
          <div className="flex items-center gap-2">
            {f.slider && <Slider label={f.label} min={f.min!} max={f.max!} step={f.step ?? 1} value={value ?? f.min} onChange={set} />}
            <NumberInput className={f.slider ? "!w-20 shrink-0" : ""} label={f.label} value={value} optional={f.optional} integer={f.integer} min={f.min} max={f.max} placeholder={f.placeholder} onChange={(v) => set(v)} />
          </div>
        );
      case "formula":
        return <FormulaField value={value ?? ""} dataset={dataset} onChange={set} />;
      case "levels":
        return <Levels params={params} dataset={dataset} value={value ?? []} onChange={set} />;
      case "level":
        return <Level label={f.label} columns={[params[f.of!] ?? []].flat()} prefer={f.prefer} none={f.optional ? f.placeholder : undefined} dataset={dataset} value={value ?? null} onChange={set} />;
      case "ranking":
        return <Ranking columns={params[f.of!] ?? []} dataset={dataset} value={value ?? []} onChange={set} />;
      case "choices":
        return <Choices options={f.options!} value={value ?? []} onChange={set} />;
      case "effects":
        return <Effects params={params} value={value ?? []} onChange={set} />;
      case "goals":
        return <Goals dataset={dataset} factors={params.factors ?? []} value={value ?? []} onChange={set} />;
      case "references":
        return <References categories={referred} dataset={dataset} value={value ?? {}} onChange={set} />;
      case "changes":
        return <Changes params={params} dataset={dataset} value={value ?? {}} onChange={set} />;
      case "products":
        return <Choices options={pairs([...(params.covariates ?? []), ...(params.strata ?? [])]).map((e): [string, string] => [e, e.replace(":", " \u00d7 ")])} value={value ?? []} onChange={set} />;
      case "profiles":
        return <Profiles params={params} dataset={dataset} value={value ?? []} naming={f.naming!} onChange={set} />;
      case "results":
        return <Results value={value ?? []} onChange={set} />;
      case "distribution":
        return <DistributionEditor value={value} onChange={set} />;
      case "text":
        return <TextInput mono label={f.label} placeholder={f.placeholder} value={value ?? ""} onChange={set} />;
      case "values":
        return <TextInput mono label={f.label} placeholder={f.placeholder} value={(value ?? []).map(editable).join("; ")} onChange={(v) => set(v.split(/[;\s]+/).map(parseNumber).filter((x) => x !== null))} />;
      case "order":
        return <OrderField value={value} onChange={set} />;
      default:
        return <ListField label={f.label} numbers={f.type === "numbers"} value={value ?? []} placeholder={f.placeholder} onChange={set} />;
    }
  };
  // A label element would steal the clicks of composed controls.
  const composed = ["columns", "formula", "levels", "order", "choices", "effects", "results", "goals", "distribution", "references", "changes", "products", "profiles", "ranking"].includes(f.type) || f.slider;
  if (composed)
    return (
      <div>
        <span className="mb-1 block text-[11.5px] text-ink-2">{f.label}</span>
        {input()}
        {f.help && <span className="mt-1 block text-[11px] text-ink-3">{f.help}</span>}
      </div>
    );
  return (
    <Labeled label={f.label} help={f.help}>
      {input()}
    </Labeled>
  );
}

export function MethodForm({ kind, className }: { kind: string; className?: string }) {
  const params = useStore((s) => s.drafts[kind]) ?? {};
  const dataset = useStore(activeDataset);
  return (
    <div className={cx("space-y-3", className)}>
      {METHODS[kind].fields.filter((f) => !f.when || f.when(params)).map((f) => (
        <FieldInput key={f.key} kind={kind} field={f} params={params} dataset={dataset} />
      ))}
    </div>
  );
}
