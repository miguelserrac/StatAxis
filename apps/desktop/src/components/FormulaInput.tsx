import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { asError, call } from "../lib/api";
import { num, parseNumber, plain } from "../lib/format";
import { language, localized, t } from "../lib/i18n";
import { columnsOf } from "../lib/methods";
import { useStore } from "../lib/store";
import type { Cell, DatasetInfo } from "../lib/types";
import { Button, cx, Select } from "./ui";

const fold = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const WORDS = ["y", "o", "no", "and", "or", "not"];

/** Column name as it is written in the formulas of the tables. */
export const columnRef = (name: string) => (/^[\p{L}_][\p{L}\p{N}_]*$/u.test(name) && !WORDS.includes(name.toLowerCase()) ? name : `\`${name.replace(/`/g, "``")}\``);
export const literal = (text: string) => `"${text.replace(/"/g, '""')}"`;
/** Function call with the names and the separator of the current language. */
export const fn = (es: string, en: string, ...args: (string | number)[]) => (language() === "en" ? `${en}(${args.join(", ")})` : `${es}(${args.join("; ")})`);

interface Suggestion {
  text: string;
  /** Written after the cursor. */
  after: string;
  label: string;
  detail: string;
}

/** Formula editor that completes the names of columns and functions. */
export function FormulaInput({ value, onChange, dataset, label, placeholder, rows = 3, exclude }: { value: string; onChange: (v: string) => void; dataset: DatasetInfo; label: string; placeholder?: string; rows?: number; exclude?: string }) {
  const functions = useStore((s) => s.catalog.formulas);
  const ref = useRef<HTMLTextAreaElement>(null);
  const [word, setWord] = useState<{ start: number; end: number; text: string } | null>(null);
  const [at, setAt] = useState(0);
  const caret = useRef<number | null>(null);
  // Before the next key arrives, so that it is written in its place.
  useLayoutEffect(() => {
    if (caret.current === null) return;
    ref.current?.focus();
    ref.current?.setSelectionRange(caret.current, caret.current);
    caret.current = null;
  });

  const look = () => {
    const el = ref.current!;
    const before = el.value.slice(0, el.selectionStart);
    // Nothing is suggested inside a text between quotes.
    if (el.selectionStart !== el.selectionEnd || (before.match(/"/g)?.length ?? 0) % 2) return setWord(null);
    const m = /(`[^`]*|[\p{L}_][\p{L}\p{N}_.]*)$/u.exec(before);
    setWord(m ? { start: m.index, end: el.selectionStart, text: m[0].replace("`", "") } : null);
    setAt(0);
  };
  const list: Suggestion[] = [];
  if (word) {
    const q = fold(word.text);
    const rank = (n: string) => (fold(n).startsWith(q) ? 0 : fold(n).includes(q) ? 1 : 2);
    const names = dataset.columns.filter((c) => c.name !== exclude && rank(c.name) < 2).sort((a, b) => rank(a.name) - rank(b.name));
    list.push(...names.slice(0, 8).map((c) => ({ text: columnRef(c.name), after: "", label: c.name, detail: t("columna") })));
    if (!value.slice(word.start).startsWith("`")) list.push(...functions.filter((f) => rank(f.name) === 0).slice(0, 8).map((f) => ({ text: `${f.name}(`, after: ")", label: f.signature, detail: f.help })));
    // A name already complete needs no help.
    if (list.length === 1 && list[0].text === word.text) list.length = 0;
  }
  const accept = (s: Suggestion) => {
    const rest = value.slice(word!.end);
    const after = s.after && !rest.startsWith("(") ? s.after : "";
    const text = after || !s.after ? s.text : s.text.slice(0, -1);
    onChange(value.slice(0, word!.start) + text + after + rest.replace(/^`/, ""));
    caret.current = word!.start + text.length;
    setWord(null);
  };
  const place = () => {
    const b = ref.current!.getBoundingClientRect();
    const above = innerHeight - b.bottom < 216 && b.top > 216;
    return { left: b.left, width: Math.max(b.width, 260), ...(above ? { bottom: innerHeight - b.top + 2 } : { top: b.bottom + 2 }) };
  };
  return (
    <div>
      <textarea
        ref={ref}
        data-autofocus
        role="combobox"
        aria-label={label}
        aria-expanded={list.length > 0}
        aria-autocomplete="list"
        rows={rows}
        spellCheck={false}
        className="field num text-[12px]"
        placeholder={placeholder}
        value={value}
        onChange={(e) => {
          onChange(e.target.value.replace(/\n/g, " "));
          requestAnimationFrame(look);
        }}
        onClick={() => setWord(null)}
        onBlur={() => setWord(null)}
        onKeyDown={(e) => {
          if (!list.length) return;
          if (e.key === "ArrowDown") setAt((at + 1) % list.length);
          else if (e.key === "ArrowUp") setAt((at - 1 + list.length) % list.length);
          else if ((e.key === "Enter" && !e.ctrlKey) || e.key === "Tab") accept(list[at]);
          else if (e.key === "Escape") setWord(null);
          else return;
          e.preventDefault();
          e.stopPropagation();
        }}
      />
      {list.length > 0 && createPortal(
        // Outside the dialog, which would cut the list.
        <ul style={place()} role="listbox" aria-label={t("Sugerencias")} className="card fixed z-[60] max-h-52 overflow-y-auto py-1 shadow-[0_6px_20px_rgba(0,0,0,0.13)]">
          {list.map((s, i) => (
            <li key={s.label + s.detail} role="option" aria-selected={i === at} ref={(el) => { if (i === at) el?.scrollIntoView({ block: "nearest" }); }} className={cx("cursor-default px-2 py-1", i === at && "bg-accent-soft")} onMouseDown={(e) => { e.preventDefault(); accept(s); }}>
              <span className="num block truncate text-[12px]">{s.label}</span>
              <span className="block truncate text-[11px] text-ink-3">{s.detail}</span>
            </li>
          ))}
        </ul>,
        document.body,
      )}
    </div>
  );
}

export interface Checked<T> {
  value: T | null;
  error: string | null;
}
/** Asks the engine while the user writes, once they pause. */
export function useCheck<T>(command: string, args: object | null, revision: number): Checked<T> {
  const [state, setState] = useState<Checked<T>>({ value: null, error: null });
  const key = JSON.stringify(args);
  useEffect(() => {
    if (!args) return setState({ value: null, error: null });
    let live = true;
    const timer = setTimeout(() => call<T>(command, args).then((value) => live && setState({ value, error: null }), (e) => live && setState({ value: null, error: asError(e).message })), 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [command, key, revision]);
  return state;
}

let KINDS: Record<string, string>;
let TESTS: [string, string][];
localized(() => {
  KINDS = { number: t("Número"), integer: t("Entero"), text: t("Texto"), date: t("Fecha"), boolean: t("Sí o no") };
  TESTS = [["=", "="], ["<>", "≠"], ["<", "<"], ["<=", "≤"], [">", ">"], [">=", "≥"], ["has", t("contiene")], ["empty", t("está vacío")], ["full", t("tiene valor")]];
});

export function FormulaPreview({ dataset, name, expression }: { dataset: DatasetInfo; name: string | null; expression: string }) {
  const { value, error } = useCheck<{ kind: string; sample: Cell[] }>("formula_check", expression.trim() ? { id: dataset.id, name, expression } : null, dataset.revision);
  return (
    <p role="status" className={cx("min-h-5 text-[12px]", error ? "text-bad" : "text-ink-2")}>
      {error ?? (value ? <>{KINDS[value.kind]}: <span className="num">{value.sample.map((v) => plain(v)).join(" · ")}{dataset.rows > value.sample.length ? " …" : ""}</span></> : "")}
    </p>
  );
}

/** Rows that meet a condition and rows left out. */
export function FilterCount({ dataset, condition }: { dataset: DatasetInfo; condition: string }) {
  const { value, error } = useCheck<[number, number]>("filter_check", condition.trim() ? { id: dataset.id, condition } : null, dataset.revision);
  if (error) return <p role="status" className="text-[12px] text-bad">{error}</p>;
  if (!value) return null;
  return <p role="status" className="num text-[12px] text-ink-2">{t("Entran {} filas y salen {}", num(value[0], 0), num(value[1] - value[0], 0))}</p>;
}

/** Condition over the rows, written by hand or put together with the pickers. */
export function ConditionInput({ dataset, value, onChange, narrow }: { dataset: DatasetInfo; value: string; onChange: (v: string) => void; narrow?: boolean }) {
  const [column, setColumn] = useState(dataset.columns[0]?.name ?? "");
  const [test, setTest] = useState("=");
  const [text, setText] = useState("");
  const [join, setJoin] = useState("&");
  const known = dataset.columns.some((c) => c.name === column) ? column : (dataset.columns[0]?.name ?? "");
  const kind = dataset.columns.find((c) => c.name === known)?.kind;
  const valued = !["empty", "full"].includes(test);
  const add = () => {
    const n = kind === "number" || kind === "integer" ? parseNumber(text) : null;
    const v = n !== null ? String(n) : literal(text.trim());
    const ref = columnRef(known);
    const empty = fn("vacio", "isempty", ref);
    const piece = test === "has" ? fn("contiene", "contains", ref, literal(text.trim())) : test === "empty" ? empty : test === "full" ? fn("no", "not", empty) : `${ref}${test}${v}`;
    const before = value.trim();
    // The alternatives are kept together when another condition is added.
    const mixed = (join === "&" && before.includes("|")) || (join === "|" && before.includes("&"));
    onChange(before ? `${mixed ? `(${before})` : before} ${join} ${piece}` : piece);
    setText("");
  };
  return (
    <div className="space-y-2">
      <FormulaInput value={value} onChange={onChange} dataset={dataset} rows={2} label={t("Condición")} placeholder={t("peso > 10 & grupo <> \"a\"")} />
      <div className={cx("grid gap-1.5", narrow ? "grid-cols-2" : "grid-cols-[1fr_110px_1fr_64px_auto]")}>
        <Select label={t("Columna")} value={known} options={columnsOf(dataset, "any").map((c) => [c, c])} onChange={setColumn} />
        <Select label={t("Comparación")} value={test} options={TESTS} onChange={setTest} />
        <input aria-label={t("Valor")} className="field" placeholder={t("Valor")} disabled={!valued} value={valued ? text : ""} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => {
          if (e.key !== "Enter" || !text.trim()) return;
          e.preventDefault();
          add();
        }} />
        <Select label={t("Unión con lo anterior")} value={join} options={[["&", t("Y")], ["|", t("O")]]} disabled={!value.trim()} onChange={setJoin} />
        <Button className={narrow ? "col-span-2" : ""} disabled={valued && !text.trim()} onClick={add}>{t("Añadir condición")}</Button>
      </div>
      <FilterCount dataset={dataset} condition={value} />
    </div>
  );
}
