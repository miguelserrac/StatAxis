import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, Plus } from "lucide-react";
import { useEffect, useRef, useState, type ClipboardEvent, type KeyboardEvent, type PointerEvent } from "react";
import { localized, t } from "../lib/i18n";
import { call } from "../lib/api";
import { auto, editable, num, pct, plain } from "../lib/format";
import { attempt, copyCells, cutCells, editColumn, editTable, freezeColumn, pasteCells, redoEdit, undoEdit, useStore } from "../lib/store";
import type { Cell, ColumnProfile, DatasetInfo, TableEdit } from "../lib/types";
import { Mini } from "./Charts";
import { cx, Menu, type MenuItem } from "./ui";

let KIND: Record<string, string>;
let KINDS: ["number" | "integer" | "text" | "date", string][];
localized(() => {
  KIND = { number: "123", integer: "12", text: "abc", boolean: t("S/N"), date: t("fecha") };
  KINDS = [["number", t("Número")], ["integer", t("Entero")], ["text", t("Texto")], ["date", t("Fecha")]];
});
const PAGE = 200;
const COLUMN = 138;
const ROW = 24;
const GUTTER = 58;
const HEADER = 68;
/** Empty rows shown after the data, where new ones can be typed. */
const SPARE = 40;

/** From the cell where the selection began to the one that moves. */
interface Selection {
  r0: number;
  c0: number;
  r: number;
  c: number;
  whole?: "rows" | "columns";
}
interface Editing {
  r: number;
  c: number;
  text: string;
  /** Started by typing, so the arrows leave the cell. */
  typed: boolean;
}

const box4 = (s: Selection) => ({ top: Math.min(s.r0, s.r), bottom: Math.max(s.r0, s.r), left: Math.min(s.c0, s.c), right: Math.max(s.c0, s.c) });
const between = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

/** Editable table. Rows are requested by pages while scrolling; the window never holds the whole dataset. */
export function DataGrid({ dataset }: { dataset: DatasetInfo }) {
  const box = useRef<HTMLDivElement>(null);
  const [pages, setPages] = useState<Record<number, Cell[][]>>({});
  const [profile, setProfile] = useState<ColumnProfile[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sel, setSel] = useState<Selection>({ r0: 0, c0: 0, r: 0, c: 0 });
  const [editing, setEditing] = useState<Editing | null>(null);
  const [renaming, setRenaming] = useState<number | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  const [fill, setFill] = useState<Selection | null>(null);
  const asked = useRef(new Set<number>());
  const drag = useRef<"cells" | "rows" | "columns" | "fill" | null>(null);
  /** Column where the writing of a row began; Enter goes back to it. */
  const home = useRef<number | null>(null);
  const done = useRef(false);
  const id = dataset.id;
  const width = dataset.columns.length;

  useEffect(() => {
    setPages({});
    setProfile(null);
    setSel({ r0: 0, c0: 0, r: 0, c: 0 });
    setEditing(null);
  }, [id]);
  useEffect(() => {
    let live = true;
    asked.current = new Set();
    setError(null);
    if (dataset.error) return;
    const load = () => call<ColumnProfile[]>("dataset_profile", { id }).then((p) => live && setProfile(p), (e) => live && setError(e.message));
    // Writing several cells in a row computes the profile only once.
    const timer = setTimeout(load, profile ? 350 : 0);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [id, dataset.revision]);

  const rows = useVirtualizer({ count: dataset.rows + SPARE, getScrollElement: () => box.current, estimateSize: () => ROW, overscan: 12, scrollPaddingEnd: HEADER });
  const cols = useVirtualizer({ count: width + 1, getScrollElement: () => box.current, estimateSize: () => COLUMN, horizontal: true, overscan: 3, paddingStart: GUTTER, scrollPaddingStart: GUTTER });
  const visible = rows.getVirtualItems();
  const first = Math.floor((visible[0]?.index ?? 0) / PAGE), last = Math.floor((visible[visible.length - 1]?.index ?? 0) / PAGE);
  useEffect(() => {
    if (dataset.error) return;
    for (let p = first; p <= last; p++) {
      if (asked.current.has(p) || p * PAGE >= Math.max(dataset.rows, 1)) continue;
      const set = asked.current;
      set.add(p);
      call<Cell[][]>("dataset_rows", { id, offset: p * PAGE, limit: PAGE }).then(
        (r) => {
          if (set !== asked.current) return;
          setPages((old) => {
            // Only the pages near the visible area are kept.
            const near = Object.entries(old).filter(([k]) => {
              const keep = Math.abs(Number(k) - p) < 8;
              if (!keep) set.delete(Number(k));
              return keep;
            });
            return { ...Object.fromEntries(near), [p]: r };
          });
        },
        (e) => set === asked.current && setError(e.message),
      );
    }
  }, [first, last, id, dataset.revision]);

  const jump = useStore((s) => s.jump);
  useEffect(() => {
    if (jump?.id !== id) return;
    setSel({ r0: jump.row, c0: jump.column, r: jump.row, c: jump.column });
    rows.scrollToIndex(jump.row, { align: "center" });
    cols.scrollToIndex(jump.column);
    useStore.setState({ jump: null });
  }, [jump]);

  if (dataset.error ?? error) return <p className="p-4 text-bad">{dataset.error ?? error}</p>;

  const total = cols.getTotalSize();
  const items = cols.getVirtualItems();
  const s = box4(sel);
  const value = (r: number, c: number) => (r < dataset.rows ? pages[Math.floor(r / PAGE)]?.[r % PAGE]?.[c] : null);
  const names = (from: number, to: number) => dataset.columns.slice(from, to + 1).map((c) => c.name);
  const calculated = (c: number) => dataset.calculated.includes(dataset.columns[c]?.name);
  const range = { row: s.top, column: s.left, rows: s.bottom - s.top + 1, columns: Math.min(s.right, width - 1) - s.left + 1 };

  const select = (next: Selection, scroll = true) => {
    setSel(next);
    const column = dataset.columns[next.c]?.name ?? null;
    if (column) useStore.setState({ column });
    if (scroll) {
      rows.scrollToIndex(next.r);
      cols.scrollToIndex(next.c);
    }
  };
  const move = (dr: number, dc: number, extend = false) => {
    const r = between(sel.r + dr, 0, dataset.rows + SPARE - 1), c = between(sel.c + dc, 0, width);
    select(extend ? { ...sel, r, c, whole: undefined } : { r0: r, c0: c, r, c });
  };
  const apply = (...edits: TableEdit[]) => attempt(() => editTable(id, edits));
  const focus = () => box.current?.focus({ preventScroll: true });

  const begin = (text?: string) => {
    if (calculated(sel.c)) {
      editColumn("formula", dataset.columns[sel.c].name);
      return;
    }
    const v = value(sel.r, sel.c);
    done.current = false;
    setSel({ r0: sel.r, c0: sel.c, r: sel.r, c: sel.c });
    setEditing({ r: sel.r, c: sel.c, text: text ?? (typeof v === "number" ? editable(v) : v === null || v === undefined ? "" : plain(v)), typed: text !== undefined });
  };
  const finish = (text: string, dr = 0, dc = 0) => {
    if (!editing || done.current) return;
    done.current = true;
    const { r, c, typed } = editing;
    const v = value(r, c);
    const before = typeof v === "number" ? editable(v) : v === null || v === undefined ? "" : plain(v);
    setEditing(null);
    if (typed ? text !== "" || before !== "" : text !== before) {
      // Shown at once; the engine answers a moment later.
      setPages((old) => {
        const p = old[Math.floor(r / PAGE)];
        if (!p?.[r % PAGE]) return old;
        const copy = p.slice();
        copy[r % PAGE] = copy[r % PAGE].map((x, i) => (i === c ? text || null : x));
        return { ...old, [Math.floor(r / PAGE)]: copy };
      });
      void apply({ op: "write", row: r, column: c, cells: [[text]] }).then((ok) => {
        if (ok) return;
        // The change was refused, so the stored value is shown again.
        setPages((old) => ({ ...old, [Math.floor(r / PAGE)]: old[Math.floor(r / PAGE)]?.map((x, i) => (i === r % PAGE ? x.map((y, k) => (k === c ? (v ?? null) : y)) : x)) ?? [] }));
      });
    }
    focus();
    if (dc && home.current === null) home.current = c;
    if (dr || dc) {
      const column = dr && home.current !== null ? home.current : between(c + dc, 0, width);
      const row = between(r + dr, 0, dataset.rows + SPARE - 1);
      if (dr) home.current = null;
      select({ r0: row, c0: column, r: row, c: column });
    }
  };

  const fillDown = (right = false) => {
    if (right ? s.right > s.left : s.bottom > s.top) void apply({ op: "fill", ...range, pattern: 1, right });
  };
  const clear = () => s.top < dataset.rows && s.left < width && void apply({ op: "clear", ...range });
  const removeRows = () => {
    const list = Array.from({ length: Math.min(s.bottom, dataset.rows - 1) - s.top + 1 }, (_, i) => s.top + i);
    if (list.length) void apply({ op: "delete_rows", rows: list }).then(() => select({ r0: s.top, c0: sel.c, r: s.top, c: sel.c }, false));
  };
  const removeColumns = (from: number, to: number) => void apply({ op: "delete_columns", columns: names(from, to) }).then(() => select({ r0: sel.r, c0: Math.max(0, from - 1), r: sel.r, c: Math.max(0, from - 1) }, false));
  const addColumn = (at: number) => void apply({ op: "add_column", at }).then((ok) => {
    if (!ok) return;
    select({ r0: 0, c0: at, r: 0, c: at });
    setRenaming(at);
  });
  const copy = (header = false) => void attempt(() => copyCells(id, range, header));

  const onKey = (e: KeyboardEvent) => {
    if (e.target !== box.current) return;
    const ctrl = e.ctrlKey || e.metaKey;
    const page = Math.max(1, Math.floor(((box.current?.clientHeight ?? 400) - HEADER) / ROW) - 1);
    const ends = { r: Math.max(0, dataset.rows - 1), c: width - 1 };
    const to = (r: number, c: number) => select(e.shiftKey ? { ...sel, r, c, whole: undefined } : { r0: r, c0: c, r, c });
    let used = true;
    if (ctrl && !e.altKey) {
      switch (e.key.toLowerCase()) {
        case "z": void attempt(() => (e.shiftKey ? redoEdit(id) : undoEdit(id))); break;
        case "y": void attempt(() => redoEdit(id)); break;
        case "a": setSel({ r0: 0, c0: 0, r: ends.r, c: ends.c }); break;
        case "d": fillDown(); break;
        case "r": fillDown(true); break;
        case "home": to(0, 0); break;
        case "end": to(ends.r, ends.c); break;
        case "arrowdown": to(sel.r >= ends.r ? sel.r : ends.r, sel.c); break;
        case "arrowup": to(0, sel.c); break;
        case "arrowleft": to(sel.r, 0); break;
        case "arrowright": to(sel.r, ends.c); break;
        default: used = false;
      }
    } else if (e.altKey) used = false;
    else {
      // Only moving elsewhere forgets where the row began.
      if (e.key.length > 1 && !["Tab", "Enter", "F2", "Backspace", "Shift"].includes(e.key)) home.current = null;
      switch (e.key) {
        case "ArrowDown": move(1, 0, e.shiftKey); break;
        case "ArrowUp": move(-1, 0, e.shiftKey); break;
        case "ArrowLeft": move(0, -1, e.shiftKey); break;
        case "ArrowRight": move(0, 1, e.shiftKey); break;
        case "PageDown": move(page, 0, e.shiftKey); break;
        case "PageUp": move(-page, 0, e.shiftKey); break;
        case "Home": to(sel.r, 0); break;
        case "End": to(sel.r, ends.c); break;
        case "Tab": move(0, e.shiftKey ? -1 : 1); break;
        case "Enter": {
          const r = between(sel.r + (e.shiftKey ? -1 : 1), 0, dataset.rows + SPARE - 1), c = home.current ?? sel.c;
          home.current = null;
          select({ r0: r, c0: c, r, c });
          break;
        }
        case "F2": begin(); break;
        case "Backspace": begin(""); break;
        case "Delete": clear(); break;
        case "Escape": select({ r0: sel.r, c0: sel.c, r: sel.r, c: sel.c }, false); break;
        default:
          if (e.key.length === 1) begin(e.key);
          else used = false;
      }
    }
    if (used) {
      e.preventDefault();
      e.stopPropagation();
    }
  };
  const onPaste = (e: ClipboardEvent) => {
    if (e.target !== box.current) return;
    e.preventDefault();
    const text = e.clipboardData.getData("text/plain");
    if (!text) return;
    const several = s.bottom > s.top || s.right > s.left;
    const single = text.replace(/\r?\n$/, "");
    if (several && !/[\t\n]/.test(single) && range.rows * range.columns <= 1e6) {
      void apply({ op: "write", row: s.top, column: s.left, cells: Array.from({ length: range.rows }, () => Array(range.columns).fill(single)) });
      return;
    }
    void attempt(async () => {
      const [r, c] = await pasteCells(id, s.top, s.left, text);
      setSel({ r0: s.top, c0: s.left, r: s.top + Math.max(r, 1) - 1, c: s.left + Math.max(c, 1) - 1 });
    });
  };

  // ------------------------------------------------------------- pointer
  const at = (e: PointerEvent) => {
    const b = box.current!.getBoundingClientRect();
    return {
      r: between(Math.floor((e.clientY - b.top + box.current!.scrollTop - HEADER) / ROW), 0, dataset.rows + SPARE - 1),
      c: between(Math.floor((e.clientX - b.left + box.current!.scrollLeft - GUTTER) / COLUMN), 0, width),
    };
  };
  const down = (e: PointerEvent, mode: "cells" | "rows" | "columns" | "fill") => {
    if (e.button !== 0) return;
    if (editing) finish((box.current?.querySelector("[data-cell-input]") as HTMLInputElement | null)?.value ?? editing.text);
    e.preventDefault();
    focus();
    home.current = null;
    drag.current = mode;
    const p = at(e);
    if (mode === "cells") select(e.shiftKey ? { ...sel, ...p, whole: undefined } : { r0: p.r, c0: p.c, ...p }, false);
    if (mode === "rows") setSel({ r0: e.shiftKey ? sel.r0 : p.r, c0: 0, r: p.r, c: Math.max(0, width - 1), whole: "rows" });
    if (mode === "columns") {
      select({ r0: 0, c0: e.shiftKey ? sel.c0 : p.c, r: Math.max(0, dataset.rows - 1), c: p.c, whole: "columns" }, false);
    }
    if (mode === "fill") setFill(sel);
  };
  const over = (e: PointerEvent) => {
    if (!drag.current) return;
    // Capturing it from the start would take the double clicks away from the cells.
    if (!box.current!.hasPointerCapture(e.pointerId)) box.current!.setPointerCapture(e.pointerId);
    const b = box.current!.getBoundingClientRect();
    box.current!.scrollBy(e.clientX > b.right - 24 ? 24 : e.clientX < b.left + GUTTER ? -24 : 0, e.clientY > b.bottom - 24 ? ROW : e.clientY < b.top + HEADER && drag.current !== "columns" ? -ROW : 0);
    const p = at(e);
    if (drag.current === "cells") setSel({ ...sel, ...p });
    if (drag.current === "rows") setSel({ ...sel, r: p.r });
    if (drag.current === "columns") setSel({ ...sel, c: Math.min(p.c, width - 1) });
    if (drag.current === "fill") {
      const [dr, dc] = [p.r - s.bottom, p.c - s.right];
      setFill(dr >= dc ? { r0: s.top, c0: s.left, r: Math.max(s.bottom, p.r), c: s.right } : { r0: s.top, c0: s.left, r: s.bottom, c: Math.max(s.right, p.c) });
    }
  };
  const up = () => {
    if (drag.current === "fill" && fill) {
      const f = box4(fill);
      const right = f.right > s.right;
      if (right || f.bottom > s.bottom) {
        void apply({ op: "fill", row: s.top, column: s.left, rows: f.bottom - s.top + 1, columns: f.right - s.left + 1, pattern: right ? s.right - s.left + 1 : s.bottom - s.top + 1, right });
        setSel({ r0: s.top, c0: s.left, r: f.bottom, c: f.right });
      }
    }
    setFill(null);
    drag.current = null;
  };

  // ---------------------------------------------------------------- menus
  const transform = (column: string, way: "transform" | "recode") => {
    useStore.setState({ column });
    editColumn(way);
  };
  const columnMenu = (i: number): MenuItem[] => {
    const c = dataset.columns[i];
    const calc = calculated(i);
    return [
      { label: t("Cambiar nombre"), run: () => setRenaming(i) },
      ...(calc ? [{ label: t("Editar fórmula"), run: () => editColumn("formula", c.name) }, { label: t("Convertir en valores"), run: () => void attempt(() => freezeColumn(id, c.name)) }] : KINDS.map(([kind, label]) => ({ label: t("Tipo: {}", label), checked: c.kind === kind, run: () => void apply({ op: "set_kind", column: c.name, kind }) }))),
      "line",
      { label: t("Orden ascendente"), run: () => void apply({ op: "sort", keys: [{ column: c.name, descending: false }] }) },
      { label: t("Orden descendente"), run: () => void apply({ op: "sort", keys: [{ column: c.name, descending: true }] }) },
      { label: t("Transformar"), disabled: c.kind !== "number" && c.kind !== "integer", run: () => transform(c.name, "transform") },
      { label: t("Recodificar"), run: () => transform(c.name, "recode") },
      "line",
      { label: t("Insertar columna a la izquierda"), run: () => addColumn(i) },
      { label: t("Insertar columna a la derecha"), run: () => addColumn(i + 1) },
      { label: t("Mover a la izquierda"), disabled: i === 0 || calc, run: () => void apply({ op: "move_column", column: c.name, to: i - 1 }) },
      { label: t("Mover a la derecha"), disabled: i >= width - dataset.calculated.length - 1 || calc, run: () => void apply({ op: "move_column", column: c.name, to: i + 1 }) },
      "line",
      { label: s.left <= i && i <= s.right && s.right > s.left && sel.whole === "columns" ? t("Eliminar {} columnas", s.right - s.left + 1) : t("Eliminar columna"), disabled: width < 2, run: () => (s.left <= i && i <= s.right && sel.whole === "columns" ? removeColumns(s.left, s.right) : removeColumns(i, i)) },
    ];
  };
  const rowsLabel = s.bottom > s.top ? t("Eliminar {} filas", s.bottom - s.top + 1) : t("Eliminar fila");
  const cellMenu = (): MenuItem[] => [
    { label: t("Cortar"), hint: "Ctrl+X", run: () => void attempt(() => cutCells(id, range)) },
    { label: t("Copiar"), hint: "Ctrl+C", run: () => copy() },
    { label: t("Copiar con encabezados"), run: () => copy(true) },
    { label: t("Vaciar"), hint: t("Supr"), run: clear },
    { label: t("Rellenar hacia abajo"), hint: "Ctrl+D", disabled: s.bottom === s.top, run: () => fillDown() },
    "line",
    { label: t("Insertar filas encima"), run: () => void apply({ op: "insert_rows", at: s.top, count: range.rows }) },
    { label: t("Insertar filas debajo"), run: () => void apply({ op: "insert_rows", at: s.bottom + 1, count: range.rows }) },
    { label: t("Subir"), disabled: s.top === 0, run: () => moveRows(-1) },
    { label: t("Bajar"), disabled: s.bottom >= dataset.rows - 1, run: () => moveRows(1) },
    { label: rowsLabel, disabled: s.top >= dataset.rows, run: removeRows },
  ];
  const moveRows = (by: number) => {
    const list = Array.from({ length: range.rows }, (_, i) => s.top + i);
    void apply({ op: "move_rows", rows: list, to: by < 0 ? s.top - 1 : s.bottom + 2 }).then(() => setSel({ ...sel, r0: sel.r0 + by, r: sel.r + by }));
  };
  const inside = (e: { clientX: number; clientY: number }) => {
    const p = at(e as PointerEvent);
    return p.r >= s.top && p.r <= s.bottom && p.c >= s.left && p.c <= s.right;
  };

  const frame = fill ? box4(fill) : s;
  return (
    <div
      ref={box}
      role="grid"
      aria-label={t("Datos de {}", dataset.name)}
      aria-rowcount={dataset.rows}
      aria-colcount={width}
      className="relative h-full select-none overflow-auto bg-surface !outline-none"
      tabIndex={0}
      onKeyDown={onKey}
      onPaste={onPaste}
      onCopy={(e) => {
        if (e.target !== box.current) return;
        e.preventDefault();
        copy();
      }}
      onCut={(e) => {
        if (e.target !== box.current) return;
        e.preventDefault();
        void attempt(() => cutCells(id, range));
      }}
      onPointerMove={over}
      onPointerUp={up}
      onPointerCancel={up}
    >
      <div className="sticky top-0 z-10 border-b border-line-strong bg-subtle" style={{ width: total, height: HEADER }}>
        <button type="button" tabIndex={-1} aria-label={t("Seleccionar todo")} className="sticky left-0 z-10 flex h-full items-end justify-end border-r border-line bg-subtle px-2 pb-1 text-[11px] text-ink-3 hover:bg-hover" style={{ width: GUTTER }} onClick={() => { setSel({ r0: 0, c0: 0, r: Math.max(0, dataset.rows - 1), c: width - 1 }); focus(); }}>{t("Fila")}</button>
        {items.map((c) => {
          const schema = dataset.columns[c.index];
          if (!schema)
            return (
              <button key="add" type="button" tabIndex={-1} title={t("Añadir columna")} aria-label={t("Añadir columna")} className="absolute top-0 flex h-full w-10 items-center justify-center text-ink-3 hover:bg-hover hover:text-ink" style={{ left: c.start }} onClick={() => addColumn(width)}>
                <Plus size={15} aria-hidden />
              </button>
            );
          const p = profile?.find((x) => x.name === schema.name);
          const calc = calculated(c.index);
          const on = c.index >= s.left && c.index <= s.right;
          return (
            <div
              key={c.key}
              role="columnheader"
              className={cx("group absolute top-0 h-full border-r border-line px-2 py-1 text-left hover:bg-hover", on && (sel.whole === "columns" ? "!bg-accent-soft" : "bg-hover"))}
              style={{ left: c.start, width: c.size }}
              title={p ? t("{}: {} ausentes, {} valores distintos", schema.name, auto(p.nulls), auto(p.distinct)) : schema.name}
              onPointerDown={(e) => renaming !== c.index && !(e.target as HTMLElement).closest("button") && down(e, "columns")}
              onDoubleClick={() => setRenaming(c.index)}
              onContextMenu={(e) => {
                e.preventDefault();
                setMenu({ x: e.clientX, y: e.clientY, items: columnMenu(c.index) });
              }}
            >
              <span className="flex h-[18px] items-center gap-1.5">
                {renaming === c.index ? (
                  <input
                    autoFocus
                    aria-label={t("Nombre de la columna")}
                    className="h-[18px] w-full rounded-sm border border-accent bg-surface px-1 !outline-none"
                    defaultValue={schema.name}
                    onFocus={(e) => e.target.select()}
                    onKeyDown={(e) => {
                      e.stopPropagation();
                      if (e.key === "Escape") e.currentTarget.value = schema.name;
                      if (e.key === "Enter" || e.key === "Escape") focus();
                    }}
                    onBlur={(e) => {
                      const to = e.target.value.trim();
                      setRenaming(null);
                      if (to && to !== schema.name) void apply({ op: "rename_column", from: schema.name, to });
                    }}
                  />
                ) : (
                  <>
                    <span className="truncate font-semibold">{schema.name}</span>
                    <span className="ml-auto shrink-0 text-[10px] text-ink-3 group-hover:hidden">{calc ? "ƒ" : KIND[schema.kind]}</span>
                    <button
                      type="button"
                      tabIndex={-1}
                      aria-label={t("Opciones de {}", schema.name)}
                      className="ml-auto hidden h-4 w-4 shrink-0 items-center justify-center rounded-sm text-ink-2 hover:bg-line group-hover:flex"
                      onClick={(e) => {
                        const b = e.currentTarget.getBoundingClientRect();
                        setMenu({ x: b.left, y: b.bottom + 2, items: columnMenu(c.index) });
                      }}
                    >
                      <ChevronDown size={12} aria-hidden />
                    </button>
                  </>
                )}
              </span>
              {p ? <Mini kind="bars" values={p.bins} height={24} /> : <span className="block h-6" />}
              <span className="num block truncate text-[10px] text-ink-3">{p ? (p.nulls ? t("{} ausentes", pct(p.null_share, 1)) : p.numeric ? `x̄ ${auto(p.numeric.mean)}` : t("{} distintos", auto(p.distinct))) : "…"}</span>
            </div>
          );
        })}
      </div>
      <div className="relative" style={{ height: rows.getTotalSize(), width: total }} onPointerDown={(e) => !(e.target as HTMLElement).closest("input,[data-part]") && down(e, "cells")} onDoubleClick={(e) => !(e.target as HTMLElement).closest("[data-part]") && !editing && begin()} onContextMenu={(e) => {
        e.preventDefault();
        if (!inside(e)) {
          const p = at(e as unknown as PointerEvent);
          select({ r0: p.r, c0: p.c, ...p }, false);
        } else setMenu({ x: e.clientX, y: e.clientY, items: cellMenu() });
      }}>
        {visible.map((r) => {
          const spare = r.index >= dataset.rows;
          const row = spare ? undefined : pages[Math.floor(r.index / PAGE)]?.[r.index % PAGE];
          const on = r.index >= s.top && r.index <= s.bottom;
          return (
            <div key={r.key} role="row" className="absolute left-0 h-6 border-b border-line leading-6" style={{ top: r.start, width: total }}>
              <span data-part="row" className={cx("num sticky left-0 z-[2] block border-r border-line px-2 text-right text-[11px] text-ink-3", on ? "bg-hover text-ink" : "bg-subtle", spare && "opacity-50")} style={{ width: GUTTER }} onPointerDown={(e) => down(e, "rows")}>{num(r.index + 1, 0)}</span>
              {items.map((c) => {
                if (c.index >= width) return null;
                const v = row?.[c.index];
                const numeric = typeof v === "number";
                return (
                  <span key={c.key} role="gridcell" className={cx("absolute top-0 h-6 truncate border-r border-line px-2", numeric && "num text-right", (v === null || v === undefined) && "text-ink-3", calculated(c.index) && !spare && "bg-subtle")} style={{ left: c.start, width: c.size }} title={typeof v === "string" && v.length > 18 ? v : undefined}>
                    {row && v !== null ? plain(v) : ""}
                  </span>
                );
              })}
            </div>
          );
        })}
        <div aria-hidden className={cx("pointer-events-none absolute z-[1] border-2", fill ? "border-dashed border-accent" : "border-accent", (s.bottom > s.top || s.right > s.left) && "bg-[color-mix(in_srgb,var(--accent)_9%,transparent)]")} style={{ top: frame.top * ROW, left: GUTTER + frame.left * COLUMN, width: (frame.right - frame.left + 1) * COLUMN, height: (frame.bottom - frame.top + 1) * ROW }} />
        {!editing && s.left < width && (
          <span data-part="fill" title={t("Arrastra para rellenar")} className="absolute z-[1] h-2 w-2 cursor-crosshair border border-surface bg-accent" style={{ top: (s.bottom + 1) * ROW - 5, left: GUTTER + (Math.min(s.right, width - 1) + 1) * COLUMN - 5 }} onPointerDown={(e) => down(e, "fill")} />
        )}
        {editing && (
          <input
            autoFocus
            data-cell-input
            aria-label={t("Valor de la celda")}
            className="num absolute z-[3] h-6 border-2 border-accent bg-surface px-1.5 !outline-none"
            style={{ top: editing.r * ROW, left: GUTTER + editing.c * COLUMN, width: Math.max(COLUMN, Math.min(480, editing.text.length * 8 + 24)) }}
            value={editing.text}
            spellCheck={false}
            onChange={(e) => setEditing({ ...editing, text: e.target.value })}
            onBlur={(e) => finish(e.target.value)}
            onKeyDown={(e) => {
              const text = e.currentTarget.value;
              const arrows: Record<string, [number, number]> = { ArrowDown: [1, 0], ArrowUp: [-1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] };
              if (e.key === "Escape") {
                done.current = true;
                setEditing(null);
                focus();
              } else if (e.key === "Enter" && !e.ctrlKey) finish(text, e.shiftKey ? -1 : 1, 0);
              else if (e.key === "Tab") finish(text, 0, e.shiftKey ? -1 : 1);
              else if (editing.typed && arrows[e.key] && !e.shiftKey) finish(text, ...arrows[e.key]);
              else return;
              e.preventDefault();
              e.stopPropagation();
            }}
          />
        )}
      </div>
      {menu && <Menu {...menu} onClose={() => { setMenu(null); if (renaming === null) focus(); }} />}
    </div>
  );
}
