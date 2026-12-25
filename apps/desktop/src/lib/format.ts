import { language, locale, t } from "./i18n.ts";
import type { Cell, NumberFormat } from "./types";

const marks = () => (language() === "es" ? { group: ".", decimal: "," } : { group: ",", decimal: "." });

/** Fixed decimals with the same rules as the reports: `1.234,50` or `1,234.50`. */
export function num(value: number, decimals: number): string {
  if (!Number.isFinite(value)) return "—";
  const m = marks();
  const [int, frac] = Math.abs(value).toFixed(decimals).split(".");
  const grouped = int.length > 4 ? int.replace(/\B(?=(\d{3})+(?!\d))/g, m.group) : int;
  const zero = /^[0.]*$/.test(int + (frac ?? ""));
  return `${value < 0 && !zero ? "-" : ""}${grouped}${frac ? m.decimal + frac : ""}`;
}

export function auto(value: number): string {
  const a = Math.abs(value);
  if (!Number.isFinite(value)) return "—";
  if (a !== 0 && (a < 1e-4 || a >= 1e12)) return value.toExponential(3).replace("e+", "e").replace(".", marks().decimal);
  if (Number.isInteger(value)) return num(value, 0);
  return num(value, a >= 1000 ? 1 : a >= 10 ? 2 : 4);
}

/** Six significant digits, for values that differ in the last ones. */
export function fine(value: number): string {
  const a = Math.abs(value);
  return Number.isInteger(value) || !Number.isFinite(value) || a < 1e-4 || a >= 1e12 ? auto(value) : num(value, Math.min(9, Math.max(0, 5 - Math.floor(Math.log10(a)))));
}

/** `1 fila` or `240 filas`. */
export const rowsText = (n: number) => (n === 1 ? t("1 fila") : t("{} filas", num(n, 0)));

export const pct = (v: number, decimals = 2) => `${num(v * 100, decimals)}${language() === "es" ? " %" : "%"}`;

export function display(v: Cell | undefined, format: NumberFormat = "auto"): string {
  if (v === null || v === undefined) return "—";
  if (typeof v === "boolean") return v ? t("Sí") : t("No");
  if (typeof v === "string") return v;
  switch (format) {
    case "integer":
      return num(v, 0);
    case "percent":
      return pct(v);
    case "p_value":
      return v < 0.001 ? `< 0${marks().decimal}001` : num(v, 4);
    case "money":
      return num(v, 2);
    case "fine":
      return fine(v);
    default:
      return auto(v);
  }
}

const trimZeros = (s: string) => (s.includes(marks().decimal) && !s.includes("e") ? s.replace(/0+$/, "").replace(/[.,]$/, "") : s);

/** Short axis labels: `2,5 M`, `120 mil` or `120k`. */
export function axis(v: number): string {
  const a = Math.abs(v);
  const trim = (x: number) => {
    if (x !== 0 && Math.abs(x) < 1e-3) return auto(x);
    return trimZeros(num(x, 3));
  };
  if (a >= 1e9) return t("{} mil M", trim(v / 1e9));
  if (a >= 1e6) return t("{} M", trim(v / 1e6));
  if (a >= 1e4) return t("{} mil", trim(v / 1e3));
  return trim(v);
}

export const megabytes = (bytes: number) => (bytes > 0 && bytes < 1048576 ? `${num(Math.max(1, bytes / 1024), 0)} KB` : `${num(bytes / 1048576, 0)} MB`);

/** Data cells: the stored value, without padding zeros. */
export function plain(v: Cell | undefined): string {
  if (typeof v !== "number") return display(v);
  return trimZeros(auto(Number(v.toPrecision(12))));
}

export const clock = (ms: number) => new Date(ms).toLocaleTimeString(locale(), { hour12: false });

/**
 * Accepts decimal comma and decimal point. With both marks the last one is the
 * decimal; a lone comma is a thousands mark only in English and only when it
 * can be one (`1,234`).
 */
export function parseNumber(input: string): number | null {
  let text = input.trim().replace(/\s|_/g, "");
  if (!text) return null;
  const comma = text.includes(","), point = text.includes(".");
  if (comma && point) text = text.lastIndexOf(",") > text.lastIndexOf(".") ? text.replace(/\./g, "").replace(",", ".") : text.replace(/,/g, "");
  else if (comma) text = language() === "en" && /^[-+]?\d{1,3}(,\d{3})+$/.test(text) ? text.replace(/,/g, "") : text.replace(",", ".");
  else if (point && language() === "es" && /^[-+]?\d{1,3}(\.\d{3}){2,}$/.test(text)) text = text.replace(/\./g, "");
  const v = Number(text);
  return Number.isFinite(v) ? v : null;
}

/** Text shown while editing a number. */
export const editable = (v: number | null | undefined) => (v === null || v === undefined ? "" : String(v).replace(".", marks().decimal));

/** Names with spaces or symbols need quotes inside formulas. */
export const quoted = (name: string) => (/^[\p{L}_][\p{L}\p{N}_.]*$/u.test(name) ? name : `\`${name}\``);
