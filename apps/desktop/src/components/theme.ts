import { useMemo } from "react";
import { useStore } from "../lib/store";
import type { ChartStyle } from "../lib/types";

/** Colours read by the canvas charts; the series follow a fixed order. */
export interface Palette {
  surface: string;
  subtle: string;
  line: string;
  strong: string;
  ink: string;
  ink2: string;
  ink3: string;
  accent: string;
  secondary: string;
  ok: string;
  bad: string;
  series: string[];
  dark: boolean;
  /** Factor over the usual thickness of the lines. */
  width?: number;
}

export function usePalette(): Palette {
  const theme = useStore((s) => s.settings.theme);
  return useMemo(() => {
    const css = getComputedStyle(document.documentElement);
    const v = (n: string) => css.getPropertyValue(n).trim();
    return {
      surface: v("--surface"), subtle: v("--subtle"), line: v("--line"), strong: v("--line-strong"), ink: v("--ink"), ink2: v("--ink-2"), ink3: v("--ink-3"),
      accent: v("--accent"), secondary: v("--secondary"), ok: v("--ok"), bad: v("--bad"), dark: theme === "dark",
      series: ["--s1", "--s2", "--s3", "--s4", "--s5", "--s6"].map(v),
    };
  }, [theme]);
}

/** Colour of the n-th series; beyond the palette everything is muted. */
export const seriesColor = (p: Palette, i: number) => p.series[i] ?? p.ink3;

export function alpha(hex: string, a: number): string {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${n >> 16},${(n >> 8) & 255},${n & 255},${a})`;
}

/** Palette of a chart with the colours chosen by hand. On a background of its
 * own the texts take the ink that can be read over it. */
export function restyled(p: Palette, style: ChartStyle | undefined): Palette {
  if (!style) return p;
  const n = style.background ? parseInt(style.background.slice(1), 16) : null;
  const light = n === null || 0.299 * (n >> 16) + 0.587 * ((n >> 8) & 255) + 0.114 * (n & 255) > 128;
  const ink = n === null ? {} : light ? { ink: "#161B22", ink2: "#4B5563", ink3: "#6B7280", line: "#DDE1E7", strong: "#C3C9D2", surface: style.background! } : { ink: "#E8EBF0", ink2: "#C3C9D2", ink3: "#A3ABB8", line: "#4A5362", strong: "#6B7688", surface: style.background! };
  return { ...p, ...ink, series: p.series.map((c, i) => style.colors?.[i] || c), width: style.width ?? 1 };
}

export const FONT = '"Segoe UI Variable Text","Segoe UI",Inter,system-ui,sans-serif';
export const MONO = '"Cascadia Mono","JetBrains Mono",Consolas,monospace';
