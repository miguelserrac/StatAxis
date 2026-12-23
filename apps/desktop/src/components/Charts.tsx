import { BarChart, BoxplotChart, CustomChart, GraphChart, HeatmapChart, LineChart, PieChart, ScatterChart } from "echarts/charts";
import { GridComponent, LegendComponent, LegendScrollComponent, MarkLineComponent, TooltipComponent, VisualMapComponent } from "echarts/components";
import * as echarts from "echarts/core";
import { LabelLayout } from "echarts/features";
import { CanvasRenderer } from "echarts/renderers";
import { useEffect, useMemo, useRef } from "react";
import uPlot from "uplot";
import { language, locale, t } from "../lib/i18n";
import { auto, axis } from "../lib/format";
import type { Chart, ChartData } from "../lib/types";
import { heightOf, styled, toOption } from "./options";
import { alpha, FONT, MONO, restyled, seriesColor, usePalette } from "./theme";

echarts.use([BarChart, BoxplotChart, CustomChart, GraphChart, HeatmapChart, LineChart, PieChart, ScatterChart, GridComponent, LegendComponent, LegendScrollComponent, MarkLineComponent, TooltipComponent, VisualMapComponent, LabelLayout, CanvasRenderer]);
const spanishDates = {
  time: {
    month: ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"],
    monthAbbr: ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"],
    dayOfWeek: ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"],
    dayOfWeekAbbr: ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
  },
};
// Only the names of the dates are used by these charts.
echarts.registerLocale("ES", spanishDates as unknown as Parameters<typeof echarts.registerLocale>[1]);

function EChart({ chart, height, onPick }: { chart: Chart; height: number; onPick?: (x: number, y: number) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const palette = usePalette();
  const pick = useRef(onPick);
  pick.current = onPick;
  useEffect(() => {
    const el = ref.current!;
    const c = echarts.init(el, null, { renderer: "canvas", locale: language().toUpperCase(), width: el.clientWidth, height });
    c.setOption(toOption(chart, palette));
    c.on("click", (e) => {
      if (Array.isArray(e.value) && chart.data.type === "heatmap") pick.current?.(Number(e.value[0]), Number(e.value[1]));
    });
    const observer = new ResizeObserver(() => el.clientWidth && c.resize({ width: el.clientWidth, height }));
    observer.observe(el);
    return () => {
      observer.disconnect();
      c.dispose();
    };
  }, [chart, palette, height]);
  return <div ref={ref} role="img" aria-label={chart.title} style={{ height }} className="w-full" />;
}

const MONTHS = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
const DAYS = ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"];
const fmtDate = uPlot.fmtDate as unknown as (tpl: string, names?: object) => (d: Date) => string;
const names = { MMMM: MONTHS, MMM: MONTHS.map((m) => m.slice(0, 3)), WWWW: DAYS, WWW: DAYS.map((d) => d.slice(0, 3)) };

type Line = Extract<ChartData, { type: "line" }>;

/** Long time series: drag to zoom, double click to restore. */
function TimeChart({ chart: original, data, height }: { chart: Chart; data: Line; height: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const usual = usePalette();
  const [chart, palette] = useMemo(() => [styled(original), restyled(usual, original.style)], [original, usual]);
  useEffect(() => {
    const el = ref.current!;
    const clean = (x: (number | null)[], ys: (number | null)[][]) => {
      const keep = x.map((_, i) => i).filter((i) => x[i] !== null);
      return [keep.map((i) => x[i] as number), ...ys.map((y) => keep.map((i) => y[i]))] as uPlot.AlignedData;
    };
    const main = data.series.filter((s) => !s.secondary);
    const tables = [...data.bands.map((b) => clean(b.x, [b.upper, b.lower])), ...data.series.map((s) => clean(s.x, [s.y])), ...data.points.map((s) => clean(s.x, [s.y]))];
    const joined = tables.length > 1 ? uPlot.join(tables) : tables[0];
    const value = (_: uPlot, v: number | null) => (v === null || v === undefined ? "—" : auto(v));
    const series: uPlot.Series[] = [{ label: t("Fecha"), value: (_, v) => (v === null ? "—" : new Date(v).toLocaleDateString(locale(), { timeZone: "UTC" })) }];
    const bands: uPlot.Band[] = [];
    data.bands.forEach((b, i) => {
      const k = series.length;
      const fill = alpha(palette.series[0], i === 0 ? 0.13 : 0.2);
      series.push({ label: t("{} sup.", b.name), stroke: "transparent", width: 0, value, points: { show: false } }, { label: t("{} inf.", b.name), stroke: "transparent", width: 0, value, points: { show: false } });
      bands.push({ series: [k, k + 1], fill });
    });
    data.series.forEach((s) =>
      series.push({ label: s.name || chart.y_label || t("Valor"), stroke: s.secondary ? palette.ink3 : seriesColor(palette, main.indexOf(s)), width: (s.secondary ? 1.25 : 1.75) * (palette.width ?? 1), dash: s.style === "dashed" ? [6, 4] : undefined, value, points: { show: false } }),
    );
    data.points.forEach((s, i) => series.push({ label: s.name, stroke: seriesColor(palette, main.length + i), paths: () => null, value, points: { show: true, size: 7, fill: palette.surface, width: 1.75 } }));
    const font = `11px ${MONO}`;
    const grid = { stroke: palette.line, width: 1 };
    const markers: uPlot.Plugin = {
      hooks: {
        draw: (u) => {
          const { ctx, bbox } = u;
          const r = devicePixelRatio;
          ctx.save();
          ctx.strokeStyle = palette.ink2;
          ctx.fillStyle = palette.ink2;
          ctx.lineWidth = r;
          ctx.setLineDash([4 * r, 4 * r]);
          ctx.font = `${Math.round(11 * r)}px ${FONT}`;
          data.markers.forEach((m, i) => {
            const at = Math.round(u.valToPos(m.value, m.axis === "x" ? "x" : "y", true));
            const inside = m.axis === "x" ? at >= bbox.left && at <= bbox.left + bbox.width : at >= bbox.top && at <= bbox.top + bbox.height;
            if (!inside) return;
            ctx.beginPath();
            if (m.axis === "x") {
              ctx.moveTo(at, bbox.top);
              ctx.lineTo(at, bbox.top + bbox.height);
              const right = at > bbox.left + bbox.width * 0.85;
              ctx.textAlign = right ? "right" : "left";
              if (data.markers.length <= 6) ctx.fillText(m.label, at + (right ? -4 : 4) * r, bbox.top + (11 + (i % 2) * 12) * r);
            } else {
              ctx.moveTo(bbox.left, at);
              ctx.lineTo(bbox.left + bbox.width, at);
              ctx.textAlign = "right";
              ctx.fillText(m.label, bbox.left + bbox.width - 4 * r, at - 4 * r);
            }
            ctx.stroke();
          });
          ctx.restore();
        },
      },
    };
    const u = new uPlot(
      {
        width: el.clientWidth, height: height - 34, ms: 1, series, bands, plugins: [markers],
        tzDate: (ts) => uPlot.tzDate(new Date(ts), "Etc/UTC"),
        fmtDate: (tpl) => (language() === "es" ? fmtDate(tpl, names) : fmtDate(tpl)),
        cursor: { points: { size: 7 }, focus: { prox: 30 } },
        scales: { y: { range: (_, lo, hi) => { const pad = (hi - lo || Math.abs(hi) || 1) * 0.06; const st = chart.style ?? {}; return [st.y_min ?? lo - pad, st.y_max ?? hi + pad]; } } },
        axes: [
          { stroke: palette.ink3, font, grid: { show: false }, ticks: { show: false }, size: 42, values: [[3.1536e10, "{YYYY}", null, null, null, null, null, null, 1], [2.4192e9, "{MMM}", "\n{YYYY}", null, null, null, null, null, 1], [8.64e7, "{D} {MMM}", "\n{YYYY}", null, null, null, null, null, 1], [3.6e6, "{HH}:{mm}", "\n{D} {MMM}", null, null, null, null, null, 1]] },
          { stroke: palette.ink3, font, grid, ticks: { show: false }, size: 62, values: (_, v) => v.map(axis) },
        ],
      },
      joined, el,
    );
    const { x_min, x_max } = chart.style ?? {};
    const [first, last] = [u.scales.x.min, u.scales.x.max];
    if ((x_min !== undefined || x_max !== undefined) && first !== undefined && last !== undefined) u.setScale("x", { min: x_min ?? first!, max: x_max ?? last! });
    const observer = new ResizeObserver(() => el.clientWidth && u.setSize({ width: el.clientWidth, height: height - 34 }));
    observer.observe(el);
    return () => {
      observer.disconnect();
      u.destroy();
    };
  }, [chart, data, palette, height]);
  return <div ref={ref} role="img" aria-label={chart.title} className={`w-full overflow-hidden${chart.style?.background ? " rounded-md" : ""}`} style={{ minHeight: height, background: chart.style?.background }} title={t("Arrastra para ampliar; doble clic para restaurar")} />;
}

export function ChartView({ chart, height, onPick }: { chart: Chart; height?: number; onPick?: (x: number, y: number) => void }) {
  const h = height ?? heightOf(chart);
  // Areas and axes on the right are only drawn by the general charts.
  if (chart.data.type === "line" && chart.data.x_axis === "time" && !chart.y2_label && chart.data.series.every((s) => !s.area || s.area === "none")) return <TimeChart chart={chart} data={chart.data} height={h} />;
  return <EChart chart={chart} height={h} onPick={onPick} />;
}

/** Small canvas drawing for headers and distribution editors. */
export function Mini({ values, x, discrete, kind, height = 26, className }: { values: number[]; x?: number[]; discrete?: boolean; kind: "bars" | "area"; height?: number; className?: string }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const palette = usePalette();
  useEffect(() => {
    const el = ref.current!;
    const draw = () => {
      const r = devicePixelRatio || 1;
      const [w, h] = [el.clientWidth, el.clientHeight];
      el.width = w * r;
      el.height = h * r;
      const g = el.getContext("2d")!;
      g.scale(r, r);
      const top = Math.max(...values, 1e-300);
      const y = (v: number) => h - 1 - (v / top) * (h - 3);
      g.strokeStyle = palette.strong;
      g.beginPath();
      g.moveTo(0, h - 0.5);
      g.lineTo(w, h - 0.5);
      g.stroke();
      if (!values.length) return;
      g.fillStyle = palette.series[0];
      if (kind === "bars" || discrete) {
        const lo = x ? Math.min(...x) : 0, hi = x ? Math.max(...x) : values.length - 1;
        const step = x ? 0 : w / values.length;
        values.forEach((v, i) => {
          const at = x ? 4 + ((x[i] - lo) / (hi - lo || 1)) * (w - 8) : i * step + step / 2;
          const width = x ? Math.max(1.5, Math.min(7, (w / values.length) * 0.6)) : Math.max(step - 1, 1);
          g.fillRect(at - width / 2, y(v), width, h - 1 - y(v));
        });
        return;
      }
      const lo = x?.[0] ?? 0, hi = x?.[x.length - 1] ?? values.length - 1;
      const px = (i: number) => (((x?.[i] ?? i) - lo) / (hi - lo || 1)) * w;
      g.beginPath();
      values.forEach((v, i) => g.lineTo(px(i), y(v)));
      g.strokeStyle = palette.series[0];
      g.lineWidth = 1.5;
      g.stroke();
      g.lineTo(w, h - 1);
      g.lineTo(0, h - 1);
      g.fillStyle = alpha(palette.series[0], 0.15);
      g.fill();
    };
    draw();
    const observer = new ResizeObserver(draw);
    observer.observe(el);
    return () => observer.disconnect();
  }, [values, x, discrete, kind, palette]);
  return <canvas ref={ref} aria-hidden style={{ height }} className={`block w-full ${className ?? ""}`} />;
}
