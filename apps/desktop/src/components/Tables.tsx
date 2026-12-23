import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp, Copy } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { language, t } from "../lib/i18n";
import { display, num } from "../lib/format";
import type { Cell, NumberFormat, ResultTable } from "../lib/types";
import { attempt, toast } from "../lib/store";
import { cx, IconButton } from "./ui";

const isNumber = (f: NumberFormat, rows: Cell[][], i: number) => f !== "auto" || rows.some((r) => typeof r[i] === "number");

/** Rows that stand out, such as totals, wherever the order puts them. */
const strongOf = (t: ResultTable) => new Set((t.strong ?? []).map((i) => t.rows[i]));
const escape = (s: string) => s.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]!);
/** Copies the table with its format for a text document, and as plain cells for a sheet. */
export async function copyTable(table: ResultTable, rows: Cell[][], numeric: boolean[]) {
  const strong = strongOf(table);
  const cell = (tag: string, v: string, i: number, border: string) => `<${tag} style="padding:2pt 5pt;text-align:${numeric[i] ? "right" : "left"};${border}">${escape(v)}</${tag}>`;
  const head = table.columns.map((c, i) => cell("th", c.label, i, "border-top:1pt solid #4B5563;border-bottom:1pt solid #4B5563;background:#F5F6F8")).join("");
  const body = rows.map((r, k) => `<tr>${r.map((v, i) => cell("td", display(v, table.columns[i].format), i, `${strong.has(r) ? "font-weight:bold;" : ""}border-bottom:${k === rows.length - 1 ? "1pt solid #4B5563" : "0.5pt solid #DDE1E7"}`)).join("")}</tr>`).join("");
  const html = `<table style="border-collapse:collapse;width:100%;font-family:Calibri,sans-serif;font-size:9pt"><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table>`;
  const text = [table.columns.map((c) => c.label), ...rows.map((r) => r.map((v, i) => (typeof v === "number" ? String(v).replace(".", language() === "es" ? "," : ".") : v === null ? "" : display(v, table.columns[i].format))))].map((r) => r.join("\t")).join("\r\n");
  await navigator.clipboard.write([new ClipboardItem({ "text/html": new Blob([html], { type: "text/html" }), "text/plain": new Blob([text], { type: "text/plain" }) })]);
  toast({ tone: "ok", text: t("Tabla copiada.") });
}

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
      return sign * (typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y), language(), { numeric: true }));
    });
  }, [table, sort]);
  const strong = useMemo(() => strongOf(table), [table]);
  const numeric = useMemo(() => table.columns.map((c, i) => isNumber(c.format, table.rows.slice(0, 50), i)), [table]);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => box.current, estimateSize: () => 25, overscan: 10 });
  const items = virtual.getVirtualItems();
  const before = items[0]?.start ?? 0;
  const after = virtual.getTotalSize() - (items[items.length - 1]?.end ?? 0);
  return (
    <section className={cx("card overflow-hidden", !compact && "mb-3")}>
      <h3 className="flex h-8 items-center justify-between border-b border-line pl-3 pr-1.5 text-[12.5px] font-semibold">
        <span className="truncate">{table.title}</span>
        <span className="flex shrink-0 items-center gap-1.5">
          <span className="num text-[11px] font-normal text-ink-3">{t("{} filas", num(rows.length, 0))}</span>
          <IconButton icon={Copy} size={13} label={t("Copiar tabla para pegarla en Word o Excel")} onClick={() => void attempt(() => copyTable(table, rows, numeric))} />
        </span>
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
              <tr key={r.index} className={cx("h-[25px] border-b border-line last:border-0 hover:bg-hover", strong.has(rows[r.index]) && "bg-subtle font-semibold")}>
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
