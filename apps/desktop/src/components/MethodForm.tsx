import { useEffect, useRef, useState } from "react";
import { call } from "../lib/api";
import { num, parseNumber, quoted } from "../lib/format";
import { columnsOf, METHODS, type Field } from "../lib/methods";
import { activeDataset, patch, useStore } from "../lib/store";
import type { ColumnProfile, DatasetInfo, Json } from "../lib/types";
import { Check, cx, Labeled, MultiPick, NumberInput, Select, Slider, TextInput } from "./ui";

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
      <textarea ref={ref} aria-label="Fórmula" rows={3} spellCheck={false} className="field num text-[12px]" placeholder="y ~ x1 + x2 + x1:x2 + C(grupo)" value={value} onChange={(e) => onChange(e.target.value)} />
      <div className="mt-1.5 flex max-h-28 flex-wrap gap-1 overflow-y-auto">
        {dataset?.columns.map((c) => (
          <button key={c.name} type="button" className="max-w-full truncate rounded-sm border border-line bg-subtle px-1.5 py-px text-[11.5px] hover:border-line-strong hover:bg-hover" title="Insertar en la fórmula" onClick={() => insert(c.name, c.kind === "number" || c.kind === "integer")}>
            {c.name}
          </button>
        ))}
      </div>
      <p className="mt-1.5 text-[11px] leading-snug text-ink-3">
        <span className="num">a:b</span> interacción, <span className="num">C(x)</span> categórica, <span className="num">I(x^2)</span> y <span className="num">log(x)</span> transformaciones, <span className="num">- 1</span> sin constante.
      </p>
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
  if (levels.length < 3) return <p className="text-[11.5px] text-ink-3">El factor no tiene más de dos niveles.</p>;
  return <MultiPick options={levels} value={value} onChange={(v) => onChange(v.slice(-2))} max={120} />;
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
      <Check checked={!value} onChange={(on) => onChange(on ? null : o)}>
        Buscar los mejores órdenes
      </Check>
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
          <div className="mt-1.5">{cell("period", "Periodo estacional", 366)}</div>
        </>
      )}
    </>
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
  const set = (v: unknown) => patch(kind, { [f.key]: v });
  if (f.type === "toggle")
    return (
      <Check checked={Boolean(value)} onChange={set}>
        {f.label}
      </Check>
    );
  const input = () => {
    switch (f.type) {
      case "column": {
        const names = columnsOf(dataset, f.accept ?? "any").map((c): [string, string] => [c, c]);
        return <Select label={f.label} value={value ?? ""} options={f.optional ? [["", "Ninguna"], ...names] : names} onChange={(v) => set(v || null)} />;
      }
      case "columns":
        return <MultiPick options={columnsOf(dataset, f.accept ?? "any")} value={value ?? []} onChange={set} />;
      case "select":
        return <Select label={f.label} value={value} options={f.options!} onChange={set} />;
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
      case "order":
        return <OrderField value={value} onChange={set} />;
      default:
        return <ListField label={f.label} numbers={f.type === "numbers"} value={value ?? []} placeholder={f.placeholder} onChange={set} />;
    }
  };
  // A label element would steal the clicks of composed controls.
  const composed = ["columns", "formula", "levels", "order"].includes(f.type) || f.slider;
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
