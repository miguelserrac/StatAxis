import type { EChartsCoreOption } from "echarts/core";
import { locale, t } from "../lib/i18n";
import { auto, axis, display, num } from "../lib/format";
import type { BarSeries, Chart, ChartData, LineSeries, Marker, PointSet } from "../lib/types";
import { alpha, FONT, MONO, restyled, seriesColor, type Palette } from "./theme";

type Data<T extends ChartData["type"]> = Extract<ChartData, { type: T }>;
type Any = Record<string, any>;

const roles = (): Record<string, string> => ({ input: t("Entrada"), equation: t("Ecuación"), output: "KPI" });
const escape = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
const row = (name: string, value: string, marker = "") => `<div style="display:flex;gap:14px;justify-content:space-between"><span>${marker}${escape(name)}</span><span style="font-family:${MONO.replace(/"/g, "'")}">${value}</span></div>`;

function base(p: Palette): Any {
  return {
    animation: false,
    textStyle: { fontFamily: FONT, color: p.ink2, fontSize: 11 },
    grid: { left: 10, right: 18, top: 14, bottom: 8, outerBoundsMode: "same", outerBoundsContain: "all" },
    tooltip: {
      confine: true, backgroundColor: p.surface, borderColor: p.strong, borderWidth: 1, padding: [6, 9], textStyle: { color: p.ink, fontSize: 11.5, fontFamily: FONT },
      extraCssText: "box-shadow:0 2px 8px rgba(0,0,0,.12);border-radius:6px;",
    },
  };
}

function valueAxis(p: Palette, name: string, vertical: boolean, extra: Any = {}): Any {
  return {
    type: "value", scale: true, name, nameLocation: "middle", nameGap: vertical ? 48 : 26, nameTextStyle: { color: p.ink3, fontSize: 11 },
    axisLine: { show: !vertical, lineStyle: { color: p.strong } }, axisTick: { show: false }, splitLine: { show: vertical, lineStyle: { color: p.line } },
    axisLabel: { color: p.ink3, fontSize: 10.5, fontFamily: MONO, formatter: axis, hideOverlap: true, ...extra.axisLabel }, ...without(extra),
  };
}
const without = ({ axisLabel: _, ...rest }: Any): Any => rest;
/** Labels only at round values when the limits come from the data. */
const INNER: Any = { axisLabel: { showMinLabel: false, showMaxLabel: false } };
const categoryAxis = (p: Palette, data: string[], extra: Any = {}): Any => ({
  type: "category", data, axisLine: { lineStyle: { color: p.strong } }, axisTick: { show: false }, axisLabel: { color: p.ink2, fontSize: 11, hideOverlap: true, width: 130, overflow: "truncate" }, ...extra,
});
const timeAxis = (p: Palette): Any => ({
  type: "time", axisLine: { lineStyle: { color: p.strong } }, axisTick: { show: false }, splitLine: { show: false }, axisLabel: { color: p.ink3, fontSize: 10.5, hideOverlap: true },
});

function legend(p: Palette, names: string[]): Any {
  const list = [...new Set(names.filter(Boolean))];
  return list.length < 2 ? {} : { legend: { data: list, top: 0, left: 8, right: 8, type: "scroll", itemWidth: 14, itemHeight: 8, itemGap: 14, textStyle: { color: p.ink2, fontSize: 11 }, pageTextStyle: { color: p.ink3 }, pageIconColor: p.ink2 } };
}
/** Reserves room above the plot for the legend and the marker labels. */
function withHeader(o: Any, markers: Marker[] = []): Any {
  const vertical = markers.filter((m) => m.axis === "x").length;
  const extra = ("legend" in o ? 20 : 0) + (vertical ? 18 : 0);
  const shift = (g: Any) => ({ ...g, top: g.top + extra });
  return { ...o, grid: Array.isArray(o.grid) ? [shift(o.grid[0]), o.grid[1]] : shift(o.grid) };
}

function markLines(p: Palette, markers: Marker[], inverse = false): Any {
  if (!markers.length) return {};
  return {
    markLine: {
      silent: true, symbol: "none", animation: false, lineStyle: { color: p.ink2, type: "dashed", width: 1 },
      // Neighbouring labels alternate between two heights.
      data: [...markers].sort((a, b) => a.value - b.value).map((m, i) => ({
        [m.axis === "x" ? "xAxis" : "yAxis"]: m.value,
        label: { formatter: m.label, color: p.ink2, fontSize: 10.5, position: m.axis === "x" ? (inverse ? "start" : "end") : "insideEndTop", rotate: 0, distance: m.axis === "x" ? 13 - (i % 2) * 11 : 3 },
      })),
    },
  };
}
const pairs = (s: { x: (number | null)[]; y: (number | null)[] }) => s.x.map((x, i) => [x, s.y[i]]);

function lineOf(l: LineSeries, color: string): Any {
  return {
    type: "line", name: l.name, data: pairs(l), showSymbol: false, symbolSize: 7, step: l.style === "step" ? "end" : false, sampling: "lttb", connectNulls: false,
    itemStyle: { color }, lineStyle: { color, width: 2, type: l.style === "dashed" ? "dashed" : "solid" }, emphasis: { disabled: true }, z: 4,
  };
}
/** Shaded area between two curves, painted as one polygon. */
function bandOf(b: { name: string; x: (number | null)[]; lower: (number | null)[]; upper: (number | null)[] }, color: string, opacity: number): Any {
  const n = b.x.length;
  return {
    type: "custom", name: b.name, silent: true, z: 1, clip: true, itemStyle: { color: alpha(color, opacity) }, data: n ? [[b.x[0], b.lower[0]]] : [], tooltip: { show: false },
    // The two extremes keep the band inside the automatic range of the axes.
    encode: { x: 0, y: 1 },
    renderItem: (_: unknown, api: Any) => {
      const pts: number[][] = [];
      for (let i = 0; i < n; i++) if (b.upper[i] !== null && b.x[i] !== null) pts.push(api.coord([b.x[i], b.upper[i]]));
      for (let i = n - 1; i >= 0; i--) if (b.lower[i] !== null && b.x[i] !== null) pts.push(api.coord([b.x[i], b.lower[i]]));
      return { type: "polygon", shape: { points: pts }, style: { fill: alpha(color, opacity) } };
    },
  };
}
function extent(values: (number | null | undefined)[]): [number, number] | null {
  let lo = Infinity, hi = -Infinity;
  for (const v of values) if (v !== null && v !== undefined && Number.isFinite(v)) {
    if (v < lo) lo = v;
    if (v > hi) hi = v;
  }
  return lo <= hi ? [lo, hi] : null;
}
function padded(e: [number, number] | null): Any {
  if (!e) return {};
  const span = e[1] - e[0] || Math.abs(e[0]) || 1;
  const raw = span / 5, unit = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].find((m) => m * unit >= raw)! * unit;
  const exact = (v: number) => Number((v * step).toPrecision(12));
  return { min: exact(Math.floor(e[0] / step + 1e-9)), max: exact(Math.ceil(e[1] / step - 1e-9)), interval: step };
}

/** Axis on the right, with a scale of its own and no grid. */
const rightAxis = (p: Palette, name: string, extra: Any = {}): Any => {
  const a = valueAxis(p, name, true, { scale: false, ...extra });
  return { ...a, position: "right", splitLine: { show: false } };
};
/** Shading under a line; the series that pile up share a stack. */
const areaOf = (s: { area?: string }, color: string): Any => (!s.area || s.area === "none" ? {} : { areaStyle: { color: alpha(color, s.area === "stacked" ? 0.55 : 0.22) }, ...(s.area === "stacked" ? { stack: "area", sampling: undefined } : {}) });

function histogram(c: Chart, d: Data<"histogram">, p: Palette): Any {
  const bars = d.counts.map((n, i) => [d.edges[i], d.edges[i + 1], n]);
  const total = d.counts.reduce((a, b) => a + b, 0) || 1;
  // A cumulative curve has its own scale, so it gets its own panel below.
  const cumulative = d.lines.filter((l) => l.secondary);
  const density = d.lines.filter((l) => !l.secondary);
  const limits = { min: d.edges[0], max: d.edges[d.edges.length - 1] };
  const o = {
    ...base(p), ...legend(p, density.length ? [t("Datos"), ...density.map((l) => l.name)] : []),
    xAxis: valueAxis(p, c.x_label, false, { ...limits, ...INNER }), yAxis: valueAxis(p, c.y_label, true, { scale: false }),
    series: [
      {
        type: "custom", name: t("Datos"), data: bars, encode: { x: [0, 1], y: 2 }, itemStyle: { color: p.series[0] }, clip: true, ...markLines(p, d.markers),
        renderItem: (_: unknown, api: Any) => {
          const a = api.coord([api.value(0), api.value(2)]), b = api.coord([api.value(1), 0]);
          return { type: "rect", shape: { x: a[0] + 0.5, y: a[1], width: Math.max(b[0] - a[0] - 1, 0.5), height: b[1] - a[1], r: [2, 2, 0, 0] }, style: { fill: p.series[0] }, emphasis: { style: { fill: alpha(p.series[0], 0.75) } } };
        },
      },
      ...density.map((l, i) => ({ ...lineOf(l, seriesColor(p, i + 1)), tooltip: { show: false } })),
    ],
  } as Any;
  if (cumulative.length) {
    const half = { left: 10, right: 18, outerBoundsMode: "same", outerBoundsContain: "all" };
    o.grid = [{ ...half, top: 14, bottom: "45%" }, { ...half, top: "60%", bottom: 8 }];
    o.xAxis = [valueAxis(p, "", false, { ...limits, axisLabel: { show: false } }), { ...o.xAxis, gridIndex: 1 }];
    o.yAxis = [o.yAxis, valueAxis(p, t("Acumulada"), true, { gridIndex: 1, min: 0, max: 1, interval: 0.5, axisLabel: { formatter: (v: number) => `${num(v * 100, 0)} %` } })];
    o.series.push(...cumulative.map((l, i) => ({ ...lineOf(l, p.series[1]), xAxisIndex: 1, yAxisIndex: 1, ...(i === 0 ? markLines(p, d.markers.map((m) => ({ ...m, label: "" }))) : {}), tooltip: { show: false } })));
  }
  o.tooltip = { ...o.tooltip, trigger: "item", formatter: (e: Any) => (e.seriesIndex === 0 ? row(t("Intervalo"), t("{} a {}", auto(e.value[0]), auto(e.value[1]))) + row(t("Frecuencia"), `${auto(e.value[2])} (${num((100 * e.value[2]) / total, 1)} %)`) : "") };
  return o;
}

function lines(c: Chart, d: Data<"line">, p: Palette): Any {
  const main = d.series.filter((s) => !s.secondary);
  const own = Boolean(c.y2_label);
  const color = (s: LineSeries) => (own ? seriesColor(p, d.series.indexOf(s)) : s.secondary ? p.ink3 : seriesColor(p, main.indexOf(s)));
  const area = d.series.some((s) => s.area && s.area !== "none");
  const left = own ? main : d.series;
  const y = valueAxis(p, c.y_label, true, area ? { scale: false } : padded(extent([...left.flatMap((s) => s.y), ...d.bands.flatMap((b) => [...b.lower, ...b.upper]), ...d.points.flatMap((s) => s.y)])));
  const o = {
    ...base(p), ...legend(p, [...d.series.map((s) => s.name), ...d.bands.map((b) => b.name), ...d.points.map((s) => s.name)]),
    xAxis: d.x_axis === "time" ? timeAxis(p) : valueAxis(p, c.x_label, false, padX(d)),
    yAxis: own ? [y, rightAxis(p, c.y2_label!, { scale: true })] : y,
    series: [
      // One band for each curve takes its colour.
      ...d.bands.map((b, i) => d.bands.length > 1 && d.bands.length === d.series.length ? bandOf(b, color(d.series[i]), 0.13) : bandOf(b, p.series[0], i === 0 ? 0.13 : 0.2)),
      ...d.series.map((s, i) => ({ ...lineOf(s, color(s)), ...areaOf(s, color(s)), ...(own && s.secondary ? { yAxisIndex: 1 } : {}), ...(i === 0 ? markLines(p, d.markers) : {}) })),
      ...d.points.map((s, i) => scatterOf(p, s, seriesColor(p, main.length + i), 8)),
    ],
  } as Any;
  o.tooltip = {
    ...o.tooltip, trigger: "axis", axisPointer: { type: "line", lineStyle: { color: p.ink3 } },
    formatter: (list: Any[]) => {
      if (!list.length) return "";
      const x = list[0].axisValue;
      const head = d.x_axis === "time" ? new Date(x).toLocaleDateString(locale(), { timeZone: "UTC" }) : `${c.x_label ? `${escape(c.x_label)}: ` : ""}${auto(Number(x))}`;
      return `<div style="font-weight:600;margin-bottom:2px">${head}</div>` + list.filter((e) => e.value?.[1] !== null && e.value?.[1] !== undefined).map((e) => row(e.seriesName || c.y_label, auto(e.value[1]), e.marker)).join("");
    },
  };
  return o;
}
function padX(d: Data<"line">): Any {
  const e = extent([...d.series.flatMap((s) => s.x), ...d.points.flatMap((s) => s.x)]);
  return e && e[0] < e[1] ? { min: e[0], max: e[1], ...INNER } : {};
}

function scatterOf(p: Palette, s: PointSet, color: string, size: number, named = false, biggest = 1, turn = Infinity): Any {
  const n = s.x.length;
  if (s.sizes?.length) {
    // The area, and not the radius, follows the value.
    const sizes = s.sizes, widest = 44 * Math.min(1, Math.max(0.25, Math.sqrt(150 / n)));
    return { type: "scatter", name: s.name, data: s.x.map((x, i) => [x, s.y[i], sizes[i]]), symbolSize: (v: number[]) => 5 + widest * Math.sqrt(Math.max(0, v[2]) / biggest), itemStyle: { color: alpha(color, 0.45), borderColor: color, borderWidth: 1 }, label: { show: n <= 20 && Boolean(s.labels?.length), color: p.ink, fontSize: 10.5, formatter: (e: Any) => s.labels?.[e.dataIndex] ?? "" }, labelLayout: { hideOverlap: true }, z: 3 };
  }
  return { type: "scatter", name: s.name, label: { show: named, position: "right", distance: 4, color: p.ink2, fontSize: 10.5, formatter: (e: Any) => s.labels?.[e.dataIndex] ?? "" }, labelLayout: s.named ? { moveOverlap: "shiftY" } : { hideOverlap: true }, data: named ? pairs(s).map((value) => ({ value, label: { position: (value[0] ?? 0) > turn ? "left" : "right" } })) : pairs(s), symbolSize: n > 1500 ? 4 : size, large: n > 3000, largeThreshold: 3000, itemStyle: { color, opacity: n > 400 ? 0.55 : 0.85, borderColor: p.surface, borderWidth: n > 400 ? 0 : 0.75 }, z: 3 };
}
function scatter(c: Chart, d: Data<"scatter">, p: Palette): Any {
  const pointsX = extent(d.points.flatMap((s) => s.x)), pointsY = extent(d.points.flatMap((s) => s.y));
  const reach = Math.max(...(pointsX ?? [0]).map(Math.abs), ...(pointsY ?? [0]).map(Math.abs)) * 0.85;
  const longest = Math.max(1e-12, ...d.vectors.flatMap((v) => v.x.map((x, i) => Math.hypot(x ?? 0, v.y[i] ?? 0))));
  const tips = d.vectors.map((v) => [((v.x[v.x.length - 1] ?? 0) / longest) * reach, ((v.y[v.y.length - 1] ?? 0) / longest) * reach]);
  const all = (k: "x" | "y") => padded(extent([...d.points.flatMap((s) => s[k]), ...d.lines.flatMap((s) => s[k]), ...tips.map((t) => (k === "x" ? t[0] * 1.3 : t[1])), ...d.markers.filter((m) => m.axis === k).map((m) => m.value)]));
  const biggest = Math.max(1e-300, ...d.points.flatMap((s) => s.sizes ?? []));
  // Scales that are not linear bring their own marks.
  const marks = c.y_ticks ?? [];
  const powers = c.x_ticks ?? [];
  const named = (list: typeof marks) => ({ color: p.ink3, fontSize: 10.5, fontFamily: MONO, customValues: list.map((m) => m.value), formatter: (v: number) => list.find((m) => Math.abs(m.value - v) < 1e-9)?.label ?? "" });
  // On probability paper each line belongs to a cloud.
  const paired = powers.length > 0 && d.points.length > 1 && d.lines.length === d.points.length;
  const y = marks.length ? { min: Math.min(marks[0].value, pointsY?.[0] ?? 0) - 0.1, max: Math.max(marks[marks.length - 1].value, pointsY?.[1] ?? 0) + 0.1, splitLine: { show: false }, axisLabel: named(marks) } : all("y");
  const o = {
    ...base(p), ...legend(p, [...d.points.map((s) => s.name), ...d.lines.map((l) => l.name), ...d.bands.map((b) => b.name)]),
    xAxis: valueAxis(p, c.x_label, false, powers.length ? { ...all("x"), axisLabel: named(powers) } : all("x")), yAxis: valueAxis(p, c.y_label, true, y),
    series: [
      ...(marks.length ? [{ type: "line", data: [], silent: true, markLine: { silent: true, symbol: "none", animation: false, label: { show: false }, lineStyle: { color: p.line, type: "solid", width: 1 }, data: marks.map((m) => ({ yAxis: m.value })) } }] : []),
      ...d.bands.map((b) => bandOf(b, p.ink3, 0.18)),
      ...d.points.map((s, i) => ({ ...scatterOf(p, s, seriesColor(p, i), 8, (s.named || (i > 0 && s.x.length <= 20)) && Boolean(s.labels?.length), biggest, pointsX ? pointsX[0] + 0.7 * (pointsX[1] - pointsX[0]) : Infinity), ...(i === 0 ? markLines(p, d.markers) : {}) })),
      ...d.lines.map((l, i) => ({ ...lineOf(l, c.style?.colors?.[d.points.length + i] || (paired ? seriesColor(p, i) : d.points.length + i < 2 ? p.series[1] : p.ink2)), tooltip: { show: false } })),
      ...(d.vectors.length
        ? [{
            type: "custom", name: t("Cargas"), silent: true, z: 5, data: tips,
            renderItem: (params: Any, api: Any) => {
              const a = api.coord([0, 0]), b = api.coord(tips[params.dataIndex]);
              // Labels of almost identical arrows are placed one above the other.
              const near = tips.slice(0, params.dataIndex).map((t) => api.coord(t)).filter((t) => Math.abs(t[1] - b[1]) < 12 && Math.abs(t[0] - b[0]) < 70).length;
              return { type: "group", children: [
                { type: "line", shape: { x1: a[0], y1: a[1], x2: b[0], y2: b[1] }, style: { stroke: p.ink2, lineWidth: 1.25 } },
                { type: "circle", shape: { cx: b[0], cy: b[1], r: 2.5 }, style: { fill: p.ink2 } },
                { type: "text", style: { text: d.vectors[params.dataIndex].name, x: b[0] + (b[0] >= a[0] ? 5 : -5), y: b[1] - near * 13, align: b[0] >= a[0] ? "left" : "right", verticalAlign: "middle", fill: p.ink, fontSize: 11, stroke: p.surface, lineWidth: 3 } },
              ] };
            },
          }]
        : []),
    ],
  } as Any;
  o.tooltip = { ...o.tooltip, trigger: "item", formatter: (e: Any) => {
    if (e.seriesType !== "scatter") return "";
    const name = d.points.find((s) => s.name === e.seriesName)?.labels?.[e.dataIndex];
    const head = [d.points.length > 1 ? e.seriesName : "", name].filter(Boolean).join(" · ");
    return (head ? `<b>${escape(head)}</b>` : "") + row(c.x_label || "x", auto(powers.length ? 10 ** e.value[0] : e.value[0])) + (marks.length ? "" : row(c.y_label || "y", auto(e.value[1]))) + (e.value.length > 2 ? row(t("Tamaño"), auto(e.value[2])) : "");
  } };
  return o;
}

function bars(c: Chart, d: Data<"bar">, p: Palette): Any {
  const single = d.series.length === 1 && !d.lines.length;
  // Without bars or areas nothing forces the axis to start at zero.
  const loose = !d.series.length && d.lines.every((l) => !l.area || l.area === "none");
  const second = !d.horizontal && d.lines.some((l) => l.secondary);
  const cat = categoryAxis(p, d.categories, d.horizontal ? { inverse: true } : { name: c.x_label, nameLocation: "middle", nameGap: 26, nameTextStyle: { color: p.ink3, fontSize: 11 } });
  const val = valueAxis(p, d.horizontal ? c.x_label || c.y_label : c.y_label, true, { scale: loose, ...(d.horizontal ? { nameGap: 26 } : {}) });
  const series = (s: BarSeries, i: number): Any => ({
    type: "bar", name: s.name, data: s.values, stack: d.stacked ? "total" : undefined, barMaxWidth: 26, barGap: "12%", barCategoryGap: "32%",
    itemStyle: { color: seriesColor(p, i), borderRadius: d.stacked ? 0 : d.horizontal ? [0, 3, 3, 0] : [3, 3, 0, 0], ...(d.stacked ? { borderColor: p.surface, borderWidth: 1 } : {}) },
    label: { show: single && d.categories.length <= 12, position: d.horizontal ? "right" : "top", color: p.ink2, fontSize: 10.5, fontFamily: MONO, formatter: (e: Any) => (e.value === null ? "" : auto(e.value)) },
    ...(i === 0 ? markLines(p, d.markers, d.horizontal) : {}),
  });
  const o = {
    ...base(p), ...legend(p, [...d.series.map((s) => s.name), ...d.lines.map((l) => l.name)]),
    xAxis: d.horizontal ? val : cat, yAxis: d.horizontal ? cat : second ? [val, rightAxis(p, c.y2_label ?? "")] : val,
    series: [...d.series.map(series), ...d.lines.map((l, i) => ({ type: "line", name: l.name, data: l.values, symbolSize: 7, showSymbol: d.categories.length <= 40, itemStyle: { color: seriesColor(p, d.series.length + i) }, lineStyle: { width: 2 }, ...(second && l.secondary ? { yAxisIndex: 1 } : {}), ...areaOf(l, seriesColor(p, d.series.length + i)) }))],
  } as Any;
  if (single && d.horizontal) o.grid = { ...o.grid, right: 54 };
  o.tooltip = { ...o.tooltip, trigger: "axis", axisPointer: { type: "shadow", shadowStyle: { color: alpha(p.ink3, 0.1) } }, formatter: (l: Any[]) => `<b>${escape(l[0]?.axisValueLabel ?? "")}</b>` + l.map((e) => row(e.seriesName || c.y_label || t("Valor"), display(e.value ?? null), e.marker)).join("") };
  return o;
}

function box(c: Chart, d: Data<"box">, p: Palette): Any {
  const color = p.series[0];
  const o = {
    ...base(p), xAxis: categoryAxis(p, d.groups.map((g) => g.name), { name: c.x_label, nameLocation: "middle", nameGap: 26, nameTextStyle: { color: p.ink3, fontSize: 11 } }), yAxis: valueAxis(p, c.y_label, true),
    series: [
      { type: "boxplot", name: t("Caja"), boxWidth: [12, 54], data: d.groups.map((g) => [g.low, g.q1, g.median, g.q3, g.high]), itemStyle: { color: alpha(color, 0.18), borderColor: color, borderWidth: 1.5 } },
      { type: "scatter", name: t("Atípicos"), data: d.groups.flatMap((g, i) => g.outliers.map((v) => [i, v])), symbolSize: 5, itemStyle: { color: "transparent", borderColor: c.style?.colors?.[1] || p.ink2, borderWidth: 1 } },
      { type: "scatter", name: t("Media"), data: d.groups.map((g, i) => [i, g.mean]), symbol: "diamond", symbolSize: 8, itemStyle: { color: c.style?.colors?.[2] || p.series[1], borderColor: p.surface, borderWidth: 1 } },
    ],
  } as Any;
  o.tooltip = {
    ...o.tooltip, trigger: "item",
    formatter: (e: Any) => {
      const g = d.groups[e.seriesType === "boxplot" ? e.dataIndex : e.value[0]];
      if (e.seriesName === t("Atípicos")) return row(t("Atípico"), auto(e.value[1]));
      return `<b>${escape(g.name)}</b>` + ([[t("Media"), g.mean], [t("Bigote superior"), g.high], ["Q3", g.q3], [t("Mediana"), g.median], ["Q1", g.q1], [t("Bigote inferior"), g.low]] as [string, number][]).map(([k, v]) => row(k, auto(v))).join("");
    },
  };
  return o;
}

/** Means with their intervals; the series are set apart within each category. */
function means(c: Chart, d: Data<"means">, p: Palette): Any {
  const n = d.categories.length;
  const gap = Math.min(0.5 / Math.max(1, d.series.length), 0.08);
  const at = (i: number, k: number) => i + (k - (d.series.length - 1) / 2) * gap;
  const names = d.series.map((s) => s.name);
  const o = {
    ...base(p), ...legend(p, names),
    xAxis: {
      ...valueAxis(p, c.x_label, false, { min: -0.5, max: n - 0.5 }), splitLine: { show: false },
      axisLabel: { color: p.ink2, fontSize: 11, hideOverlap: true, width: 130, overflow: "truncate", customValues: d.categories.map((_, i) => i), formatter: (v: number) => d.categories[Math.round(v)] ?? "" },
    },
    yAxis: valueAxis(p, c.y_label, true, padded(extent(d.series.flatMap((s) => [...s.mean, ...s.low, ...s.high])))),
    series: d.series.flatMap((s, k) => [
      { type: "line", name: s.name, data: s.mean.map((m, i) => [at(i, k), m]), symbol: "circle", symbolSize: 7, showSymbol: true, itemStyle: { color: seriesColor(p, k) }, lineStyle: { color: seriesColor(p, k), width: 1.75 }, z: 4 },
      {
        type: "custom", name: s.name, silent: true, clip: true, z: 3, itemStyle: { color: seriesColor(p, k) }, data: s.mean.map((_, i) => [at(i, k), s.low[i], s.high[i]]).filter((v) => v[1] !== null && v[2] !== null), encode: { x: 0, y: [1, 2] },
        renderItem: (_: unknown, api: Any) => {
          const a = api.coord([api.value(0), api.value(1)]), b = api.coord([api.value(0), api.value(2)]);
          const line = (x1: number, y1: number, x2: number, y2: number) => ({ type: "line", shape: { x1, y1, x2, y2 }, style: { stroke: seriesColor(p, k), lineWidth: 1.5 * (p.width ?? 1) } });
          return { type: "group", children: [line(a[0], a[1], b[0], b[1]), line(a[0] - 4, a[1], a[0] + 4, a[1]), line(b[0] - 4, b[1], b[0] + 4, b[1])] };
        },
      },
    ]),
  } as Any;
  o.tooltip = {
    ...o.tooltip, trigger: "item",
    formatter: (e: Any) => {
      if (e.seriesType !== "line") return "";
      const s = d.series[Math.floor(e.seriesIndex / 2)], i = e.dataIndex;
      return `<b>${escape([d.categories[i], s.name && (d.legend ? `${d.legend} = ${s.name}` : s.name)].filter(Boolean).join(" · "))}</b>` + row(t("Media"), auto(s.mean[i] ?? NaN)) + (s.low[i] === null ? "" : row(t("Intervalo"), t("{} a {}", auto(s.low[i]!), auto(s.high[i] ?? NaN))));
    },
  };
  return o;
}

function heatmap(d: Data<"heatmap">, p: Palette): Any {
  const diverging = d.min < 0;
  const data = d.y.flatMap((_, i) => d.x.map((_, j) => [j, i, d.values[i][j]])).filter((v) => v[2] !== null);
  const neutral = p.dark ? "#2A313C" : "#EDEFF2";
  const show = d.x.length <= 14;
  const strong = (v: number) => (diverging ? Math.abs(v) / Math.max(Math.abs(d.min), Math.abs(d.max)) : (v - d.min) / (d.max - d.min || 1)) > 0.62;
  const o = {
    ...base(p),
    xAxis: { ...categoryAxis(p, d.x), position: "bottom", axisLine: { show: false }, axisLabel: { color: p.ink2, fontSize: 11, rotate: d.x.length > 6 ? 40 : 0, width: 100, overflow: "truncate", interval: 0 } },
    yAxis: { ...categoryAxis(p, d.y, { inverse: true }), axisLine: { show: false }, axisLabel: { color: p.ink2, fontSize: 11, width: 110, overflow: "truncate", interval: 0 } },
    visualMap: { show: false, min: d.min, max: d.max, inRange: { color: diverging ? [p.dark ? "#D07F45" : "#B4581A", neutral, p.dark ? "#2F9ABF" : "#0F5C75"] : [neutral, p.dark ? "#2F9ABF" : "#0F5C75"] } },
    series: [{
      type: "heatmap", itemStyle: { borderColor: p.surface, borderWidth: 2, borderRadius: 2 }, emphasis: { itemStyle: { borderColor: p.ink2, borderWidth: 1 } },
      data: data.map((v) => ({ value: v, label: { color: strong(v[2] as number) ? "#FFFFFF" : p.ink } })),
      label: { show, fontFamily: MONO, fontSize: d.x.length > 9 ? 9.5 : 11, formatter: (e: Any) => num(e.value[2], Math.abs(d.max) > 10 ? 0 : 2) },
    }],
  } as Any;
  o.tooltip = { ...o.tooltip, trigger: "item", formatter: (e: Any) => row(`${d.y[e.value[1]]} · ${d.x[e.value[0]]}`, num(e.value[2], 3)) };
  return o;
}

/** Part of a polygon of points [x, y, height] where `f` is positive. */
function clip(p: number[][], f: (q: number[]) => number): number[][] {
  const out: number[][] = [];
  p.forEach((a, i) => {
    const b = p[(i + 1) % p.length], u = f(a), v = f(b);
    if (u >= 0) out.push(a);
    if ((u > 0 && v < 0) || (u < 0 && v > 0)) out.push(a.map((x, k) => x + (u / (u - v)) * (b[k] - x)));
  });
  return out;
}

/** Every level adds a coat of colour over the ones below. The plane is a rectangle or the triangle of a mixture. */
function contour(c: Chart, d: Data<"contour">, p: Palette): Any {
  const triangle = d.corners.length === 3, tall = d.y[d.y.length - 1] - d.y[0], slope = 2 * tall;
  const inside = (x: number, y: number) => !triangle || (slope * x - y > -1e-9 && slope * (1 - x) - y > -1e-9);
  const cells: number[][][] = [];
  for (let i = 1; i < d.y.length; i++) for (let j = 1; j < d.x.length; j++) {
    const cell = [[i - 1, j - 1], [i - 1, j], [i, j], [i, j - 1]].map(([r, k]) => [d.x[k], d.y[r], d.values[r][k]]);
    if (cell.some((q) => q[2] === null)) continue;
    const all = cell as number[][];
    cells.push(triangle ? clip(clip(all, (q) => slope * q[0] - q[1]), (q) => slope * (1 - q[0]) - q[1]) : all);
  }
  const coats = [null, ...d.lines.map((l) => l.value)].map((level) => (level === null ? cells : cells.map((q) => clip(q, (v) => v[2] - level))).filter((q) => q.length > 2));
  const color = seriesColor(p, 0), size = triangle ? { width: 340, height: 340 * tall } : null;
  const hidden = triangle ? { show: false, scale: false } : { splitLine: { show: false } };
  const probes = d.y.flatMap((y, i) => d.x.map((x, j) => [x, y, d.values[i][j]])).filter((v) => v[2] !== null && inside(v[0] as number, v[1] as number));
  const share = (x: number, y: number) => { const last = y / tall, mid = x - last / 2; return [1 - mid - last, mid, last]; };
  const o = {
    ...base(p), ...legend(p, d.points.map((s) => s.name)),
    xAxis: { ...valueAxis(p, triangle ? "" : c.x_label, false, { min: d.x[0], max: d.x[d.x.length - 1], ...INNER, ...hidden }) },
    yAxis: { ...valueAxis(p, triangle ? "" : c.y_label, true, { min: d.y[0], max: d.y[d.y.length - 1], ...INNER, ...hidden }) },
    series: [
      {
        type: "custom", name: "", silent: true, z: 1, data: [[d.x[0], d.y[0]]], encode: { x: 0, y: 1 }, tooltip: { show: false },
        renderItem: (_: unknown, api: Any) => {
          const at = (q: number[]) => api.coord(q) as number[];
          const [left, bottom] = at([d.x[0], d.y[0]]), [right, top] = at([d.x[d.x.length - 1], d.y[d.y.length - 1]]);
          const path = (q: number[][]) => q.map((v, k) => { const [a, b] = at(v); return `${k ? "L" : "M"}${a.toFixed(1)} ${b.toFixed(1)}`; }).join("");
          const children: Any[] = coats.map((coat, k) => ({ type: "path", shape: { pathData: coat.map((q) => `${path(q)}Z`).join("") || "M0 0" }, style: { fill: color, opacity: k ? 0.12 : 0.05 } }));
          const placed: number[][] = [], labels: Any[] = [];
          for (const l of d.lines) {
            children.push({ type: "path", shape: { pathData: l.segments.map((s) => path([[s[0], s[1]], [s[2], s[3]]])).join("") }, style: { fill: "none", stroke: color, lineWidth: p.width ?? 1 } });
            // The value goes where the line is farthest from the other values.
            const free = (q: number[]) => Math.min(...placed.map((v) => Math.hypot(v[0] - q[0], 1.6 * (v[1] - q[1]))), 2 * (q[0] - left), 2 * (right - q[0]), 3 * (q[1] - top), 3 * (bottom - q[1]));
            let spot: number[] | null = null, room = 26;
            for (const s of l.segments) {
              const q = at([(s[0] + s[2]) / 2, (s[1] + s[3]) / 2]), f = free(q);
              if (f > room) [spot, room] = [q, f];
            }
            if (!spot) continue;
            placed.push(spot);
            labels.push({ type: "text", style: { text: axis(l.value), x: spot[0], y: spot[1], align: "center", verticalAlign: "middle", fill: p.ink, fontSize: 10.5, fontFamily: MONO, stroke: p.surface, lineWidth: 2.5 } });
          }
          if (triangle) {
            const name = (text: string, x: number, y: number, align = "center") => ({ type: "text", style: { text, x, y, align, verticalAlign: "middle", fill: p.ink2, fontSize: 11.5 } });
            children.push({ type: "polygon", shape: { points: [[left, bottom], [right, bottom], [(left + right) / 2, top]] }, style: { fill: "none", stroke: p.strong, lineWidth: 1 } });
            labels.push(name(d.corners[0], left, bottom + 13, "left"), name(d.corners[1], right, bottom + 13, "right"), name(d.corners[2], (left + right) / 2, top - 11));
          }
          return { type: "group", children: [...children, ...labels] };
        },
      },
      // Invisible points give the height under the cursor.
      { type: "scatter", name: "", data: probes, symbolSize: 13, itemStyle: { opacity: 0 }, emphasis: { disabled: true }, z: 2 },
      ...d.points.map((s, i) => { const last = i + 1 === d.points.length; return { ...scatterOf(p, s, last ? seriesColor(p, 1) : p.ink2, last ? 12 : 7), z: 4 }; }),
    ],
  } as Any;
  if (size) o.grid = { ...size, left: "center", top: 26, containLabel: false };
  o.tooltip = { ...o.tooltip, trigger: "item", formatter: (e: Any) => {
    const [x, y, v] = e.value;
    const where = triangle ? share(x, y).map((s, k) => row(d.corners[k], `${num(100 * s, 1)} %`)).join("") : row(c.x_label, auto(x)) + row(c.y_label, auto(y));
    return (e.seriesName ? `<b>${escape(e.seriesName)}</b>` : "") + where + (v === undefined ? "" : row(t("Altura"), auto(v)));
  } };
  return o;
}

/** Slices with their name and share written next to them. */
function pie(d: Data<"pie">, p: Palette): Any {
  const total = d.values.reduce((a, b) => a + b, 0) || 1;
  const o = {
    ...base(p),
    series: [{
      type: "pie", radius: ["0%", "76%"], center: ["50%", "50%"], startAngle: 90, itemStyle: { borderColor: p.surface, borderWidth: 1.5 }, emphasis: { scale: false },
      label: { color: p.ink2, fontSize: 11, formatter: (e: Any) => `${e.name} · ${num((100 * e.value) / total, 1)} %` }, labelLine: { length: 8, length2: 8, lineStyle: { color: p.strong } },
      data: d.categories.map((name, i) => ({ name, value: d.values[i], itemStyle: { color: seriesColor(p, i) } })),
    }],
  } as Any;
  o.tooltip = { ...o.tooltip, trigger: "item", formatter: (e: Any) => row(e.name, `${auto(e.value)} (${num((100 * e.value) / total, 1)} %)`) };
  return o;
}

/** Every pair of columns: points below the diagonal and correlations above. */
function matrix(d: Data<"matrix">, p: Palette): Any {
  const k = d.names.length;
  const ranges = d.columns.map((c) => {
    const e = extent(c) ?? [0, 1];
    const pad = (e[1] - e[0] || 1) * 0.06;
    return [e[0] - pad, e[1] + pad];
  });
  const cells = d.names.flatMap((_, i) => d.names.map((_, j) => [j, i]));
  const axis = { type: "value", min: 0, max: k, show: false };
  const o = {
    ...base(p), ...legend(p, d.groups), xAxis: axis, yAxis: { ...axis, inverse: true },
    series: [
      {
        type: "custom", data: cells, silent: true, clip: false,
        renderItem: (params: Any, api: Any) => {
          const [j, i] = cells[params.dataIndex];
          const a = api.coord([j, i]), b = api.coord([j + 1, i + 1]);
          const [w, h] = [b[0] - a[0] - 4, b[1] - a[1] - 4];
          const middle = { x: a[0] + w / 2, y: a[1] + h / 2, align: "center", verticalAlign: "middle" };
          const children: Any[] = [{ type: "rect", shape: { x: a[0], y: a[1], width: w, height: h }, style: { fill: "none", stroke: p.line } }];
          if (i === j) children.push({ type: "text", style: { ...middle, text: d.names[i], fill: p.ink, fontFamily: FONT, fontSize: 12, fontWeight: 600, width: w - 6, overflow: "truncate" } });
          else if (j > i) children.push({ type: "text", style: { ...middle, text: num(d.correlations[i][j] ?? NaN, 2), fill: p.ink2, fontFamily: MONO, fontSize: 11 + 9 * Math.abs(d.correlations[i][j] ?? 0) } });
          else d.columns[j].forEach((x, r) => {
            const y = d.columns[i][r];
            if (x === null || y === null) return;
            const [rx, ry] = [ranges[j], ranges[i]];
            children.push({ type: "circle", shape: { cx: a[0] + ((x - rx[0]) / (rx[1] - rx[0])) * w, cy: a[1] + h - ((y - ry[0]) / (ry[1] - ry[0])) * h, r: 1.8 }, style: { fill: alpha(seriesColor(p, d.codes[r] ?? 0), 0.65) } });
          });
          return { type: "group", children };
        },
      },
      // Only their colours are shown, in the legend.
      ...d.groups.map((name, i) => ({ type: "scatter", name, data: [], itemStyle: { color: seriesColor(p, i) } })),
    ],
  } as Any;
  return o;
}

function dendrogram(c: Chart, d: Data<"dendrogram">, p: Palette): Any {
  const n = d.labels.length;
  const xs: number[] = [], hs: number[] = [];
  // Leaves are placed in the order in which the merges visit them.
  const order: number[] = [];
  const visit = [n + d.merges.length - 1];
  while (visit.length) {
    const k = visit.pop()!;
    if (k < n) order.push(k);
    else visit.push(d.merges[k - n].right, d.merges[k - n].left);
  }
  order.forEach((leaf, i) => ((xs[leaf] = i), (hs[leaf] = 0)));
  const segments = d.merges.map((m, i) => {
    const [a, b] = [xs[m.left], xs[m.right]];
    const s = [a, hs[m.left], b, hs[m.right], m.height];
    xs[n + i] = (a + b) / 2;
    hs[n + i] = m.height;
    return s;
  });
  const top = Math.max(...d.merges.map((m) => m.height), 1e-9);
  const o = {
    ...base(p), xAxis: categoryAxis(p, order.map((i) => d.labels[i]), { axisLabel: { show: n <= 60, color: p.ink3, fontSize: 9.5, rotate: 60, width: 70, overflow: "truncate", interval: 0 } }),
    yAxis: valueAxis(p, c.y_label, true, { ...padded([0, top]), scale: false, min: 0 }),
    series: [
      {
        type: "custom", data: segments, encode: { x: [0, 2], y: 4 }, clip: true, tooltip: { formatter: (e: Any) => row(t("Distancia"), auto(e.value[4])) },
        renderItem: (_: unknown, api: Any) => {
          const [a, b, t1, t2] = [api.coord([api.value(0), api.value(1)]), api.coord([api.value(2), api.value(3)]), api.coord([api.value(0), api.value(4)]), api.coord([api.value(2), api.value(4)])];
          return { type: "polyline", shape: { points: [a, t1, t2, b] }, style: { stroke: api.value(4) > d.cut ? p.ink3 : p.series[0], lineWidth: 1.25 * (p.width ?? 1), fill: "none" } };
        },
      },
      { type: "line", data: [], ...markLines(p, [{ axis: "y", value: d.cut, label: t("Corte") }]) },
    ],
  } as Any;
  return o;
}

function graph(d: Data<"graph">, p: Palette): Any {
  const columns = new Map<number, string[]>();
  d.nodes.forEach((n) => columns.set(n.depth, [...(columns.get(n.depth) ?? []), n.id]));
  const tallest = Math.max(1, ...[...columns.values()].map((c) => c.length));
  const color = (r: string) => (r === "input" ? p.series[0] : r === "output" ? p.series[1] : p.ink3);
  const o = {
    ...base(p),
    series: [{
      type: "graph", layout: "none", roam: true, left: 70, right: 80, top: 18, bottom: 26, edgeSymbol: ["none", "arrow"], edgeSymbolSize: 7, lineStyle: { color: p.strong, width: 1.25, curveness: 0.08 }, emphasis: { focus: "adjacency", lineStyle: { color: p.ink2 } },
      label: { show: true, position: "bottom", distance: 4, color: p.ink, fontSize: 11 },
      data: d.nodes.map((n) => {
        const c = columns.get(n.depth)!;
        return { id: n.id, name: n.label, role: n.role, x: n.depth * 220, y: ((c.indexOf(n.id) + 0.5) / c.length) * tallest * 62, symbol: n.role === "input" ? "circle" : n.role === "output" ? "diamond" : "rect", symbolSize: n.role === "equation" ? [16, 11] : 14, itemStyle: { color: color(n.role) } };
      }),
      links: d.edges.map(([source, target]) => ({ source, target })),
    }],
  } as Any;
  o.tooltip = { ...o.tooltip, formatter: (e: Any) => (e.dataType === "node" ? `${roles()[e.data.role] ?? t("Nodo")}: <b>${escape(e.data.name)}</b>` : "") };
  return o;
}

/** The chart with the texts edited by hand. */
export function styled(c: Chart): Chart {
  const s = c.style ?? {};
  return { ...c, title: s.title ?? c.title, x_label: s.x_label ?? c.x_label, y_label: s.y_label ?? c.y_label };
}

/** Limits, thickness and background chosen by hand, over the usual option. */
export function toOption(chart: Chart, palette: Palette): EChartsCoreOption {
  const c = styled(chart), s = c.style;
  const o = usual(c, restyled(palette, s)) as Any;
  if (!s) return o;
  if (s.background) o.backgroundColor = s.background;
  const bound = (a: Any | undefined, min?: number, max?: number) => {
    if (!a || a.type !== "value" || (min === undefined && max === undefined)) return;
    const { interval: _, ...rest } = a;
    Object.assign(a, rest, { min: min ?? a.min, max: max ?? a.max, interval: undefined });
  };
  const list = (a: Any | Any[]) => (Array.isArray(a) ? a : [a]);
  if (c.data.type !== "means") list(o.xAxis).forEach((a) => bound(a, s.x_min, s.x_max));
  bound(list(o.yAxis)[0], s.y_min, s.y_max);
  const f = s.width ?? 1;
  if (f !== 1) for (const line of o.series as Any[]) {
    if (line.lineStyle?.width) line.lineStyle = { ...line.lineStyle, width: line.lineStyle.width * f };
    if (line.type === "boxplot") line.itemStyle = { ...line.itemStyle, borderWidth: line.itemStyle.borderWidth * f };
  }
  return o;
}

function usual(c: Chart, p: Palette): EChartsCoreOption {
  const d = c.data;
  switch (d.type) {
    case "histogram":
      return withHeader(histogram(c, d, p), d.markers);
    case "line":
      return withHeader(lines(c, d, p), d.markers);
    case "scatter":
      return withHeader(scatter(c, d, p), d.markers);
    case "bar":
      return withHeader(bars(c, d, p), d.markers);
    case "box":
      return box(c, d, p);
    case "means":
      return withHeader(means(c, d, p));
    case "heatmap":
      return heatmap(d, p);
    case "contour":
      return withHeader(contour(c, d, p));
    case "pie":
      return pie(d, p);
    case "matrix":
      return withHeader(matrix(d, p));
    case "dendrogram":
      return dendrogram(c, d, p);
    case "graph":
      return graph(d, p);
  }
}

export function heightOf(c: Chart): number {
  const d = c.data;
  if (d.type === "heatmap") return Math.min(620, Math.max(250, d.y.length * 34 + 90));
  if (d.type === "bar" && d.horizontal) return Math.min(560, Math.max(230, d.categories.length * 27 * Math.max(1, d.stacked ? 1 : d.series.length * 0.7) + 60));
  if (d.type === "matrix") return Math.min(760, Math.max(280, d.names.length * 125));
  if (d.type === "pie") return 300;
  if (d.type === "contour") return d.corners.length ? 374 : 340;
  if (d.type === "histogram" && d.lines.some((l) => l.secondary)) return 320;
  if (d.type === "graph") return Math.min(520, Math.max(260, Math.max(...d.nodes.map((n) => d.nodes.filter((m) => m.depth === n.depth).length)) * 58 + 50));
  return 280;
}
