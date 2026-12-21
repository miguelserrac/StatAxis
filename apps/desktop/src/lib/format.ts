import type { Cell, NumberFormat } from "./types";

/** Fixed decimals with the same rules as the reports: `1.234,50`. */
export function num(value: number, decimals: number): string {
  if (!Number.isFinite(value)) return "—";
  const [int, frac] = Math.abs(value).toFixed(decimals).split(".");
  const grouped = int.length > 4 ? int.replace(/\B(?=(\d{3})+(?!\d))/g, ".") : int;
  const zero = /^[0.]*$/.test(int + (frac ?? ""));
  return `${value < 0 && !zero ? "-" : ""}${grouped}${frac ? `,${frac}` : ""}`;
}

export function auto(value: number): string {
  const a = Math.abs(value);
  if (!Number.isFinite(value)) return "—";
  if (a !== 0 && (a < 1e-4 || a >= 1e12)) return value.toExponential(3).replace("e+", "e").replace(".", ",");
  if (Number.isInteger(value)) return num(value, 0);
  return num(value, a >= 1000 ? 1 : a >= 10 ? 2 : 4);
}

export const pct = (v: number, decimals = 2) => `${num(v * 100, decimals)} %`;

export function display(v: Cell | undefined, format: NumberFormat = "auto"): string {
  if (v === null || v === undefined) return "—";
  if (typeof v === "boolean") return v ? "Sí" : "No";
  if (typeof v === "string") return v;
  switch (format) {
    case "integer":
      return num(v, 0);
    case "percent":
      return pct(v);
    case "p_value":
      return v < 0.001 ? "< 0,001" : num(v, 4);
    case "money":
      return num(v, 2);
    default:
      return auto(v);
  }
}

/** Short axis labels: `2,5 M`, `120 mil`. */
export function axis(v: number): string {
  const a = Math.abs(v);
  const trim = (x: number) => {
    if (x !== 0 && Math.abs(x) < 1e-3) return auto(x);
    const s = num(x, 3);
    return s.includes(",") ? s.replace(/0+$/, "").replace(/,$/, "") : s;
  };
  if (a >= 1e9) return `${trim(v / 1e9)} mil M`;
  if (a >= 1e6) return `${trim(v / 1e6)} M`;
  if (a >= 1e4) return `${trim(v / 1e3)} mil`;
  return trim(v);
}

export const megabytes = (bytes: number) => (bytes > 0 && bytes < 1048576 ? `${num(Math.max(1, bytes / 1024), 0)} KB` : `${num(bytes / 1048576, 0)} MB`);

/** Data cells: the stored value, without padding zeros. */
export function plain(v: Cell | undefined): string {
  if (typeof v !== "number") return display(v);
  const s = auto(Number(v.toPrecision(12)));
  return s.includes(",") && !s.includes("e") ? s.replace(/,?0+$/, "") : s;
}

export const clock = (ms: number) => new Date(ms).toLocaleTimeString("es-ES", { hour12: false });

/** Accepts decimal comma and decimal point. */
export function parseNumber(text: string): number | null {
  let t = text.trim().replace(/\s|_/g, "");
  if (!t) return null;
  if (t.includes(",")) t = t.replace(/\./g, "").replace(",", ".");
  const v = Number(t);
  return Number.isFinite(v) ? v : null;
}

/** Text shown while editing a number. */
export const editable = (v: number | null | undefined) => (v === null || v === undefined ? "" : String(v).replace(".", ","));

/** Names with spaces or symbols need quotes inside formulas. */
export const quoted = (name: string) => (/^[\p{L}_][\p{L}\p{N}_.]*$/u.test(name) ? name : `\`${name}\``);
