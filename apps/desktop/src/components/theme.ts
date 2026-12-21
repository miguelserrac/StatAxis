import { useMemo } from "react";
import { useStore } from "../lib/store";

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

export const FONT = '"Segoe UI Variable Text","Segoe UI",Inter,system-ui,sans-serif';
export const MONO = '"Cascadia Mono","JetBrains Mono",Consolas,monospace';
