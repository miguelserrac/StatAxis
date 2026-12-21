import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { call } from "../lib/api";
import { auto, display, num, pct, plain } from "../lib/format";
import { useStore } from "../lib/store";
import type { Cell, ColumnProfile, DatasetInfo, NumberFormat, ResultTable } from "../lib/types";
import { Mini } from "./Charts";
import { cx } from "./ui";

const KIND: Record<string, string> = { number: "123", integer: "12", text: "abc", boolean: "S/N", date: "fecha" };
const PAGE = 200;
const COLUMN = 138;

/** Rows are requested by pages while scrolling; the window never holds the whole dataset. */
export function DataGrid({ dataset }: { dataset: DatasetInfo }) {
  const box = useRef<HTMLDivElement>(null);
  const [pages, setPages] = useState<Record<number, Cell[][]>>({});
  const [profile, setProfile] = useState<ColumnProfile[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const asked = useRef(new Set<number>());
  const column = useStore((s) => s.column);
  const version = JSON.stringify([dataset.id, dataset.recipe, dataset.source, dataset.rows]);

  useEffect(() => {
    let live = true;
    asked.current = new Set();
    setPages({});
    setProfile(null);
    setError(null);
    if (dataset.error) return;
    call<ColumnProfile[]>("dataset_profile", { id: dataset.id }).then((p) => live && setProfile(p), (e) => live && setError(e.message));
    return () => {
      live = false;
    };
  }, [version]);

  const rows = useVirtualizer({ count: dataset.rows, getScrollElement: () => box.current, estimateSize: () => 24, overscan: 12 });
  const cols = useVirtualizer({ count: dataset.columns.length, getScrollElement: () => box.current, estimateSize: () => COLUMN, horizontal: true, overscan: 3, paddingStart: 58 });
  const visible = rows.getVirtualItems();
  const first = Math.floor((visible[0]?.index ?? 0) / PAGE), last = Math.floor((visible[visible.length - 1]?.index ?? 0) / PAGE);
  useEffect(() => {
    if (dataset.error || !dataset.rows) return;
    for (let p = first; p <= last; p++) {
      if (asked.current.has(p)) continue;
      const set = asked.current;
      set.add(p);
      call<Cell[][]>("dataset_rows", { id: dataset.id, offset: p * PAGE, limit: PAGE }).then(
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
  }, [first, last, version]);

  if (dataset.error ?? error) return <p className="p-4 text-bad">{dataset.error ?? error}</p>;
  const width = cols.getTotalSize();
  const items = cols.getVirtualItems();
  return (
    <div ref={box} className="h-full overflow-auto bg-surface" tabIndex={0} aria-label={`Datos de ${dataset.name}`}>
      <div className="sticky top-0 z-10 border-b border-line-strong bg-subtle" style={{ width, height: 68 }}>
        <div className="sticky left-0 z-10 flex h-full w-[58px] items-end justify-end border-r border-line bg-subtle px-2 pb-1 text-[11px] text-ink-3">Fila</div>
        {items.map((c) => {
          const schema = dataset.columns[c.index];
          const p = profile?.[c.index];
          return (
            <button
              key={c.key}
              type="button"
              className={cx("absolute top-0 h-full border-r border-line px-2 py-1 text-left hover:bg-hover", column === schema.name && "bg-accent-soft")}
              style={{ left: c.start, width: c.size }}
              title={p ? `${schema.name}: ${auto(p.nulls)} ausentes, ${auto(p.distinct)} valores distintos` : schema.name}
              onClick={() => useStore.setState({ column: schema.name, inspector: true })}
            >
              <span className="flex items-baseline gap-1.5">
                <span className="truncate font-semibold">{schema.name}</span>
                <span className="ml-auto shrink-0 text-[10px] text-ink-3">{KIND[schema.kind]}</span>
              </span>
              {p ? <Mini kind="bars" values={p.bins} height={24} /> : <span className="block h-6" />}
              <span className="num block truncate text-[10px] text-ink-3">{p ? (p.nulls ? `${pct(p.null_share, 1)} ausentes` : p.numeric ? `x̄ ${auto(p.numeric.mean)}` : `${auto(p.distinct)} distintos`) : "…"}</span>
            </button>
          );
        })}
      </div>
      <div className="relative" style={{ height: rows.getTotalSize(), width }}>
        {visible.map((r) => {
          const row = pages[Math.floor(r.index / PAGE)]?.[r.index % PAGE];
          return (
            <div key={r.key} className="absolute left-0 h-6 border-b border-line leading-6 hover:bg-hover" style={{ top: r.start, width }}>
              <span className="num sticky left-0 z-[1] block w-[58px] border-r border-line bg-subtle px-2 text-right text-[11px] text-ink-3">{num(r.index + 1, 0)}</span>
              {items.map((c) => {
                const v = row?.[c.index];
                const numeric = typeof v === "number";
                return (
                  <span key={c.key} className={cx("selectable absolute top-0 truncate px-2", numeric && "num text-right", (v === null || v === undefined) && "text-ink-3")} style={{ left: c.start, width: c.size }}>
                    {row ? plain(v) : ""}
                  </span>
                );
              })}
            </div>
          );
        })}
      </div>
    </div>
  );
}

const isNumber = (f: NumberFormat, rows: Cell[][], i: number) => f !== "auto" || rows.some((r) => typeof r[i] === "number");

/** Result table: sortable, and virtual when it has many rows. */
export function TableView({ table, compact }: { table: ResultTable; compact?: boolean }) {
  const [sort, setSort] = useState<{ i: number; down: boolean } | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const rows = useMemo(() => {
    if (!sort) return table.rows;
    const sign = sort.down ? -1 : 1;
    return [...table.rows].sort((a, b) => {
      const [x, y] = [a[sort.i], b[sort.i]];
      if (x === null || y === null) return x === y ? 0 : x === null ? 1 : -1;
      return sign * (typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y), "es", { numeric: true }));
    });
  }, [table, sort]);
  const numeric = useMemo(() => table.columns.map((c, i) => isNumber(c.format, table.rows.slice(0, 50), i)), [table]);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => box.current, estimateSize: () => 25, overscan: 10 });
  const items = virtual.getVirtualItems();
  const before = items[0]?.start ?? 0;
  const after = virtual.getTotalSize() - (items[items.length - 1]?.end ?? 0);
  return (
    <section className={cx("card overflow-hidden", !compact && "mb-3")}>
      <h3 className="flex h-8 items-center justify-between border-b border-line px-3 text-[12.5px] font-semibold">
        <span className="truncate">{table.title}</span>
        <span className="num text-[11px] font-normal text-ink-3">{num(rows.length, 0)} filas</span>
      </h3>
      <div ref={box} className="max-h-[420px] overflow-auto">
        <table className="w-full border-collapse text-left">
          <thead className="sticky top-0 z-[1] bg-subtle">
            <tr>
              {table.columns.map((c, i) => (
                <th key={i} scope="col" aria-sort={sort?.i === i ? (sort.down ? "descending" : "ascending") : "none"} className="border-b border-line-strong p-0 font-semibold">
                  <button type="button" className={cx("flex h-7 w-full items-center gap-1 whitespace-nowrap px-3 text-[11.5px] text-ink-2 hover:text-ink", numeric[i] && "justify-end")} onClick={() => setSort(sort?.i !== i ? { i, down: false } : sort.down ? null : { i, down: true })}>
                    {c.label}
                    {sort?.i === i && (sort.down ? <ArrowDown size={11} aria-hidden /> : <ArrowUp size={11} aria-hidden />)}
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {before > 0 && <tr style={{ height: before }} />}
            {items.map((r) => (
              <tr key={r.index} className="h-[25px] border-b border-line last:border-0 hover:bg-hover">
                {rows[r.index].map((v, i) => (
                  <td key={i} className={cx("selectable max-w-96 truncate whitespace-nowrap px-3", numeric[i] && "num text-right")} title={typeof v === "string" && v.length > 40 ? v : undefined}>
                    {display(v, table.columns[i].format)}
                  </td>
                ))}
              </tr>
            ))}
            {after > 0 && <tr style={{ height: after }} />}
          </tbody>
        </table>
      </div>
    </section>
  );
}
