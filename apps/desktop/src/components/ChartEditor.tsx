import { RotateCcw } from "lucide-react";
import { type ReactNode, useMemo, useState } from "react";
import { t } from "../lib/i18n";
import { attempt, styleChart } from "../lib/store";
import type { Chart, ChartStyle } from "../lib/types";
import { ChartView } from "./Charts";
import { usePalette } from "./theme";
import { Button, Check, IconButton, Labeled, Modal, NumberInput, Slider, TextInput } from "./ui";

/** Name of each colour that the chart uses, in the order of the palette. */
function colorsOf(c: Chart): string[] {
  const d = c.data;
  const names = (list: { name: string }[], from = 0) => list.map((s, i) => s.name || t("Serie {}", from + i + 1));
  switch (d.type) {
    case "histogram":
      return [t("Datos"), ...names(d.lines, 1)];
    case "line":
      return [...names(d.series.filter((s) => !s.secondary || c.y2_label)), ...names(d.points, d.series.length)];
    case "scatter":
      return d.points.length ? [...names(d.points), ...names(d.lines, d.points.length)] : names(d.lines);
    case "bar":
      return [...names(d.series), ...names(d.lines, d.series.length)];
    case "box":
      return [t("Caja"), t("Atípicos"), t("Media")];
    case "means":
      return names(d.series);
    case "heatmap":
      return [];
    case "contour":
      return [t("Superficie"), ...d.points.slice(-1).map((s) => s.name)];
    case "pie":
      return d.categories;
    case "matrix":
      return d.groups.length ? d.groups : [t("Datos")];
    case "dendrogram":
      return [t("Ramas")];
    case "graph":
      return [t("Entradas"), t("Resultados"), t("Ecuaciones")];
  }
}
/** Axes with a numeric scale: the only ones that admit limits. */
const scales = (c: Chart) => {
  const d = c.data;
  const x = ["histogram", "line", "scatter"].includes(d.type) || (d.type === "bar" && d.horizontal);
  const y = !["heatmap", "contour", "graph", "pie", "matrix"].includes(d.type) && !(d.type === "bar" && d.horizontal);
  return { x, y, time: d.type === "line" && d.x_axis === "time" };
};

const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div>
    <span className="mb-1 block text-[11.5px] text-ink-2">{label}</span>
    <div className="flex items-center gap-2">{children}</div>
  </div>
);

function Limit({ label, value, time, onChange }: { label: string; value?: number; time: boolean; onChange: (v: number | undefined) => void }) {
  if (!time) return <NumberInput optional label={label} placeholder={t("automático")} value={value} onChange={(v) => onChange(v ?? undefined)} />;
  return <input type="date" aria-label={label} className="field" value={value === undefined ? "" : new Date(value).toISOString().slice(0, 10)} onChange={(e) => onChange(e.target.valueAsNumber || undefined)} />;
}

/** Edits the look of a chart over a live preview; its data never change. */
export function ChartEditor({ id, chart, onClose }: { id: string; chart: Chart; onClose: () => void }) {
  const [style, setStyle] = useState<ChartStyle>(chart.style ?? {});
  const palette = usePalette();
  const set = (c: Partial<ChartStyle>) => setStyle((s) => ({ ...s, ...c }));
  const draft = useMemo(() => ({ ...chart, style }), [chart, style]);
  const colors = colorsOf(chart).slice(0, palette.series.length);
  const { x, y, time } = scales(chart);
  const wrong = (a?: number, b?: number) => a !== undefined && b !== undefined && a >= b;
  const bad = wrong(style.x_min, style.x_max) || wrong(style.y_min, style.y_max);
  const color = (i: number, v: string) => {
    const list = Array.from({ length: Math.max(style.colors?.length ?? 0, i + 1) }, (_, k) => style.colors?.[k] ?? "");
    list[i] = v;
    set({ colors: list.some(Boolean) ? list : undefined });
  };
  const text = (key: "title" | "x_label" | "y_label", label: string) => (
    <Labeled label={label}>
      <TextInput live value={style[key] ?? chart[key]} onChange={(v) => set({ [key]: v === chart[key] ? undefined : v })} />
    </Labeled>
  );
  const save = async () => {
    // Undefined values are left out, so an untouched style is an empty one.
    await styleChart(id, chart.id, JSON.parse(JSON.stringify(style)));
    onClose();
  };
  return (
    <Modal
      title={t("Editar gráfico")}
      width={1080}
      onClose={onClose}
      footer={
        <>
          <Button icon={RotateCcw} disabled={!Object.values(style).some((v) => v !== undefined)} onClick={() => setStyle({})}>{t("Restablecer")}</Button>
          <span className="flex-1" />
          <Button onClick={onClose}>{t("Cancelar")}</Button>
          <Button variant="primary" disabled={bad} onClick={() => void attempt(save)}>{t("Aplicar")}</Button>
        </>
      }
    >
      <div className="grid grid-cols-[minmax(0,1fr)_300px] gap-4">
        <figure className="min-w-0 self-start">
          <figcaption className="mb-1 truncate text-center font-semibold">{style.title ?? chart.title}</figcaption>
          <ChartView chart={draft} height={400} />
        </figure>
        <div className="space-y-3">
          {text("title", t("Título"))}
          {!["graph", "heatmap", "pie", "matrix"].includes(chart.data.type) && !(chart.data.type === "contour" && chart.data.corners.length > 0) && (
            <div className="grid grid-cols-2 gap-2">
              {text("x_label", t("Eje horizontal"))}
              {text("y_label", t("Eje vertical"))}
            </div>
          )}
          {x && (
            <Row label={t("Rango horizontal")}>
              <Limit time={time} label={t("Mínimo del eje horizontal")} value={style.x_min} onChange={(x_min) => set({ x_min })} />
              <Limit time={time} label={t("Máximo del eje horizontal")} value={style.x_max} onChange={(x_max) => set({ x_max })} />
            </Row>
          )}
          {y && (
            <Row label={t("Rango vertical")}>
              <Limit time={false} label={t("Mínimo del eje vertical")} value={style.y_min} onChange={(y_min) => set({ y_min })} />
              <Limit time={false} label={t("Máximo del eje vertical")} value={style.y_max} onChange={(y_max) => set({ y_max })} />
            </Row>
          )}
          {bad && <p role="alert" className="text-bad">{t("El mínimo de un eje debe ser menor que su máximo.")}</p>}
          {colors.length > 0 && (
            <div>
              <span className="mb-1 block text-[11.5px] text-ink-2">{t("Colores")}</span>
              <ul className="space-y-1">
                {colors.map((name, i) => (
                  <li key={i} className="flex h-7 items-center gap-2">
                    <input type="color" aria-label={t("Color de {}", name)} className="h-6 w-9 shrink-0 cursor-pointer rounded border border-line bg-transparent p-0.5" value={(style.colors?.[i] || palette.series[i]).toLowerCase()} onChange={(e) => color(i, e.target.value)} />
                    <span className="min-w-0 flex-1 truncate">{name}</span>
                    {style.colors?.[i] && <IconButton icon={RotateCcw} size={12} label={t("Color habitual")} onClick={() => color(i, "")} />}
                  </li>
                ))}
              </ul>
            </div>
          )}
          {!["graph", "heatmap", "pie", "matrix"].includes(chart.data.type) && (
            <Row label={t("Grosor de las líneas")}>
              <Slider label={t("Grosor de las líneas")} min={0.25} max={4} step={0.25} value={style.width ?? 1} onChange={(v) => set({ width: v === 1 ? undefined : v })} />
              <span className="num w-10 text-right">{`${style.width ?? 1}×`}</span>
            </Row>
          )}
          <div className="flex h-7 items-center gap-2">
            <Check checked={Boolean(style.background)} onChange={(on) => set({ background: on ? "#ffffff" : undefined })}>{t("Color de fondo")}</Check>
            {style.background && <input type="color" aria-label={t("Color de fondo")} className="h-6 w-9 cursor-pointer rounded border border-line bg-transparent p-0.5" value={style.background} onChange={(e) => set({ background: e.target.value })} />}
          </div>
          <Check checked={Boolean(style.show_title)} onChange={(on) => set({ show_title: on || undefined })}>{t("Escribir el título dentro de la imagen")}</Check>
        </div>
      </div>
    </Modal>
  );
}
