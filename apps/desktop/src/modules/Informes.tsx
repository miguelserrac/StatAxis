import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, GripVertical, Heading, ImagePlus, NotebookText, StickyNote, Trash2, X } from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { t } from "../lib/i18n";
import { num } from "../lib/format";
import { ChartView } from "../components/Charts";
import { Kpis, Stale } from "../components/ResultView";
import { Button, Check, cx, Empty, IconButton, Labeled, Select, Slider, TextInput } from "../components/ui";
import { call } from "../lib/api";
import { attempt, newId, openResult, pickImages, updateLayout, updateProject, useStore } from "../lib/store";
import type { Outline, Part, ReportBlock, ResultRecord } from "../lib/types";

const setBlocks = (report: ReportBlock[]) => updateProject({ report });
const add = (...b: ReportBlock[]) => setBlocks([...useStore.getState().project.report, ...b]);
export const addHeading = () => add({ type: "heading", id: newId("b"), text: t("Nuevo apartado"), level: 1 });
export const addNote = () => add({ type: "note", id: newId("b"), text: "" });
export async function addImages() {
  const list = await pickImages();
  if (list.length) await add(...list.map((i): ReportBlock => ({ type: "image", id: newId("b"), image_id: i.id, title: i.name.replace(/\.\w+$/, ""), width: 100 })));
}

/** Stored pictures, asked once each. */
const pictures = new Map<string, Promise<string>>();
function Picture({ id, alt, className, width }: { id: string; alt: string; className?: string; width?: number }) {
  const [url, setUrl] = useState("");
  useEffect(() => {
    if (!pictures.has(id)) pictures.set(id, call<string>("image", { id }));
    let on = true;
    pictures.get(id)!.then((u) => on && setUrl(u), () => pictures.delete(id));
    return () => void (on = false);
  }, [id]);
  return url ? <img src={url} alt={alt} className={className} style={width ? { width: `${width}%` } : undefined} /> : <div className="h-24" />;
}

type Item = Outline["items"][number];
const nameOf = (i: Pick<Item, "kind">) => (i.kind === "table" ? t("Tabla") : t("Figura"));

/** Number of a table or figure; without a written one it follows the order. */
function NumberField({ item, value, onChange }: { item?: Item; value?: string; onChange: (v: string | undefined) => void }) {
  return <TextInput label={t("Número")} title={t("Vacío, la numeración es automática. Admite letras: 9b")} className="!w-16 text-center" value={value ?? ""} placeholder={item?.auto ? item.number : "—"} onChange={(v) => onChange(v.trim() || undefined)} />;
}

/** What each result shows in the report, with its numbers and titles. */
function Contents({ record, parts, items, onChange }: { record: ResultRecord; parts: Record<string, Part>; items: Item[]; onChange: (p: Record<string, Part>) => void }) {
  const set = (key: string, c: Part) => {
    const p = { ...parts[key], ...c };
    const { [key]: _, ...rest } = parts;
    onChange(p.hidden || p.number || p.title ? { ...rest, [key]: p } : rest);
  };
  const texts = ([["title", t("Título del análisis"), true], ["metrics", t("Indicadores"), record.metrics.length > 0], ["equation", t("Ecuación"), Boolean(record.equation)], ["interpretation", t("Interpretación"), record.interpretation.length > 0], ["assumptions", t("Supuestos y comprobaciones"), record.assumptions.length > 0]] as [string, string, boolean][]).filter((x) => x[2]);
  const list = [
    ...record.charts.map((c) => ({ key: `chart:${c.id}`, kind: "figure" as const, title: c.style?.title ?? c.title })),
    ...record.tables.map((x) => ({ key: `table:${x.id}`, kind: "table" as const, title: x.title })),
  ];
  const all = [...texts.map((x) => x[0]), ...list.map((x) => x.key)];
  const show = (visible: (key: string) => boolean) => onChange(Object.fromEntries(all.map((k) => [k, { ...parts[k], hidden: !visible(k) || undefined }] as [string, Part]).filter(([, p]) => p.hidden || p.number || p.title)));
  const main = new Set([...record.charts.filter((c) => c.section === "summary").map((c) => `chart:${c.id}`), ...record.tables.filter((x) => x.section === "summary").map((x) => `table:${x.id}`), "title", "interpretation", "equation"]);
  return (
    <div className="mt-2 rounded-md border border-line bg-subtle p-3">
      <div className="mb-2 flex flex-wrap items-center gap-x-4 gap-y-1.5">
        {texts.map(([key, label]) => (
          <Check key={key} checked={!parts[key]?.hidden} onChange={(on) => set(key, { hidden: !on || undefined })}>{label}</Check>
        ))}
      </div>
      <ul className="divide-y divide-line border-y border-line">
        {list.map(({ key, kind, title }) => {
          const item = items.find((i) => i.key === key);
          const on = !parts[key]?.hidden;
          return (
            <li key={key} className="flex items-center gap-2 py-1">
              <span className="w-20 shrink-0">
                <Check checked={on} onChange={(v) => set(key, { hidden: !v || undefined })}>{nameOf({ kind })}</Check>
              </span>
              {on && <NumberField item={item} value={parts[key]?.number} onChange={(number) => set(key, { number })} />}
              {on ? <TextInput label={t("Título")} value={parts[key]?.title ?? title} onChange={(v) => set(key, { title: v.trim() && v !== title ? v : undefined })} /> : <span className="min-w-0 flex-1 truncate text-ink-3">{title}</span>}
            </li>
          );
        })}
      </ul>
      <div className="mt-2 flex gap-2">
        <Button onClick={() => show(() => true)}>{t("Todo")}</Button>
        <Button onClick={() => show((k) => main.has(k))}>{t("Solo lo principal")}</Button>
        <Button onClick={() => show(() => false)}>{t("Nada")}</Button>
      </div>
    </div>
  );
}

function ResultBlock({ block, items, onChange }: { block: Extract<ReportBlock, { type: "result" }>; items: Item[]; onChange: (c: Partial<ReportBlock>) => void }) {
  const id = block.result_id;
  const parts = block.parts ?? {};
  const [record, setRecord] = useState<ResultRecord | null>(useStore.getState().records[id] ?? null);
  const [missing, setMissing] = useState(false);
  const [open, setOpen] = useState(false);
  const computed = useStore((s) => s.results.find((r) => r.id === id)?.created_at);
  const lang = useStore((s) => s.settings.lang);
  const read = useRef(lang);
  useEffect(() => {
    // The engine writes the texts, so another language needs another reading.
    if (record && read.current === lang && (!computed || computed === record.created_at)) return;
    read.current = lang;
    call<ResultRecord>("result", { id }).then(setRecord, () => setMissing(true));
  }, [id, computed, lang]);
  if (missing) return <p className="text-bad">{t("El resultado ya no está en el proyecto. Quita este bloque o vuelve a ejecutar el análisis.")}</p>;
  if (!record) return <div className="h-40" />;
  const chart = record.charts.find((c) => c.section === "summary" && !parts[`chart:${c.id}`]?.hidden);
  const caption = chart && items.find((i) => i.key === `chart:${chart.id}`);
  return (
    <>
      <div className="flex items-start gap-2">
        <button type="button" className={cx("min-w-0 flex-1 text-left text-[14px] font-semibold hover:underline", parts.title?.hidden && "text-ink-3")} title={t("Abrir el análisis")} onClick={() => void attempt(() => openResult(id))}>
          {parts.title?.title ?? record.title}
        </button>
        <Button icon={open ? ChevronDown : ChevronRight} aria-expanded={open} onClick={() => setOpen(!open)}>{t("Contenido ({})", items.length)}</Button>
      </div>
      <p className="mb-2 text-ink-2">{record.subtitle}</p>
      <Stale id={id} />
      {!parts.metrics?.hidden && <Kpis metrics={record.metrics.slice(0, 6)} />}
      {chart && <ChartView chart={chart} height={230} />}
      {caption && <p className="mb-1 text-center text-[12px] text-ink-2"><b>{`${nameOf(caption)} ${caption.number}.`}</b> {caption.title}</p>}
      {!parts.interpretation?.hidden && <p className="selectable mt-1 leading-relaxed text-ink-2">{record.interpretation[0]}</p>}
      {open && <Contents record={record} parts={parts} items={items} onChange={(p) => onChange({ parts: p })} />}
    </>
  );
}

function ImageBlock({ block, item, onChange }: { block: Extract<ReportBlock, { type: "image" }>; item?: Item; onChange: (c: Partial<ReportBlock>) => void }) {
  const [width, setWidth] = useState(block.width);
  useEffect(() => setWidth(block.width), [block.width]);
  return (
    <>
      <Picture id={block.image_id} alt={block.title} width={width} className="mx-auto block rounded-sm" />
      <div className="mt-2 flex items-center gap-2">
        <span className="shrink-0 font-semibold">{t("Figura")}</span>
        <NumberField item={item} value={block.number} onChange={(number) => onChange({ number })} />
        <TextInput label={t("Título")} value={block.title} onChange={(title) => onChange({ title })} />
        <span className="flex w-40 shrink-0 items-center gap-2" title={t("Ancho de la imagen")}>
          <Slider label={t("Ancho de la imagen")} min={10} max={100} step={5} value={width} onChange={setWidth} onCommit={() => width !== block.width && onChange({ width })} />
          <span className="num w-10 text-right">{`${width} %`}</span>
        </span>
      </div>
    </>
  );
}

function TextBlock({ value, onChange, heading, small, placeholder }: { value: string; onChange: (v: string) => void; heading?: boolean; small?: boolean; placeholder: string }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const props = { value: text, placeholder, "aria-label": placeholder, onBlur: () => text !== value && onChange(text) };
  return heading ? (
    <input {...props} className={cx("w-full rounded-sm bg-transparent px-1 font-semibold hover:bg-subtle", small ? "text-[15px]" : "text-[17px]")} onChange={(e) => setText(e.target.value)} />
  ) : (
    <textarea {...props} rows={Math.min(14, Math.max(2, text.split("\n").length))} className="w-full resize-y rounded-sm bg-transparent px-1 leading-relaxed hover:bg-subtle" onChange={(e) => setText(e.target.value)} />
  );
}

function PageSetup() {
  const l = useStore((s) => s.project.layout);
  const [open, setOpen] = useState(false);
  const logos = async () => {
    const list = await pickImages();
    if (list.length) await updateLayout({ logos: [...useStore.getState().project.layout.logos, ...list.map((i) => i.id)] });
  };
  const extras = [l.cover && t("portada"), l.header && t("encabezado"), l.page_numbers && t("números de página")].filter(Boolean).join(", ");
  return (
    <section className="card mb-3">
      <button type="button" aria-expanded={open} className="flex h-9 w-full items-center gap-2 px-4 text-left" onClick={() => setOpen(!open)}>
        {open ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
        <span className="font-semibold">{t("Portada y página")}</span>
        <span className="truncate text-ink-3">{extras}</span>
      </button>
      {open && (
        <div className="grid grid-cols-2 gap-x-4 gap-y-3 border-t border-line px-4 py-3">
          <div className="col-span-full flex flex-wrap gap-x-5 gap-y-1.5">
            <Check checked={l.cover} onChange={(cover) => updateLayout({ cover })}>{t("Portada")}</Check>
            <Check checked={l.page_numbers} onChange={(page_numbers) => updateLayout({ page_numbers })}>{t("Números de página")}</Check>
            <Check checked={l.provenance} onChange={(provenance) => updateLayout({ provenance })}>{t("Datos, semilla y fecha de cada análisis")}</Check>
            <Check checked={l.datasets} onChange={(datasets) => updateLayout({ datasets })}>{t("Apartado final con los datos utilizados")}</Check>
          </div>
          <Labeled label={t("Encabezado de las páginas")}>
            <TextInput value={l.header} onChange={(header) => updateLayout({ header })} />
          </Labeled>
          {l.cover && (
            <>
              <Labeled label={t("Subtítulo")}>
                <TextInput value={l.subtitle} onChange={(subtitle) => updateLayout({ subtitle })} />
              </Labeled>
              <Labeled label={t("Autores, uno por línea")}>
                <Lines value={l.authors} onChange={(authors) => updateLayout({ authors })} />
              </Labeled>
              <Labeled label={t("Fecha u otros datos")}>
                <Lines value={l.date} onChange={(date) => updateLayout({ date })} />
              </Labeled>
              <div className="col-span-full">
                <span className="mb-1 block text-[11.5px] text-ink-2">{t("Logotipos")}</span>
                <div className="flex flex-wrap items-center gap-2">
                  {l.logos.map((id) => (
                    <span key={id} className="relative rounded-md border border-line bg-white p-1.5">
                      <Picture id={id} alt={t("Logotipo")} className="h-12 max-w-40 object-contain" />
                      <IconButton icon={X} size={11} label={t("Quitar logotipo")} className="!absolute -right-2 -top-2 !h-5 !w-5 rounded-full border border-line bg-surface" onClick={() => updateLayout({ logos: l.logos.filter((x) => x !== id) })} />
                    </span>
                  ))}
                  <Button icon={ImagePlus} onClick={() => void attempt(logos)}>{t("Añadir logotipo")}</Button>
                </div>
              </div>
            </>
          )}
        </div>
      )}
    </section>
  );
}
function Lines({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  return <textarea rows={3} className="field !h-auto resize-y py-1.5" value={text} onChange={(e) => setText(e.target.value)} onBlur={() => text !== value && onChange(text)} />;
}

/** Numbers and words, asked again after each change of the report. */
function useOutline(): Outline | null {
  const project = useStore((s) => s.project);
  const results = useStore((s) => s.results);
  const restyled = useStore((s) => s.restyled);
  const lang = useStore((s) => s.settings.lang);
  const [outline, setOutline] = useState<Outline | null>(null);
  const asked = useRef(0);
  useEffect(() => {
    const n = ++asked.current;
    // The project is sent first, so that the answer already counts the change.
    void call("project_set", project).then(() => call<Outline>("report_outline")).then((o) => n === asked.current && setOutline(o), () => undefined);
  }, [project, results, restyled, lang]);
  return outline;
}

function Words({ outline }: { outline: Outline }) {
  const line = (label: ReactNode, words: number, tables: number, strong = false) => (
    <>
      <td className={cx("max-w-0 truncate py-1 pl-3", strong && "font-semibold")}>{label}</td>
      <td className={cx("num w-14 py-1 text-right", strong && "font-semibold")}>{num(words, 0)}</td>
      <td className="num w-14 py-1 pr-3 text-right text-ink-3">{num(tables, 0)}</td>
    </>
  );
  return (
    <section className="card mb-3 overflow-hidden">
      <table className="w-full table-fixed text-left text-[12px]">
        <thead className="border-b border-line">
          <tr>
            <th className="py-1.5 pl-3 text-[12.5px] font-semibold">{t("Palabras")}</th>
            <th className="w-14 text-right text-[11px] font-normal text-ink-3">{t("texto")}</th>
            <th className="w-16 pr-3 text-right text-[11px] font-normal text-ink-3" title={t("Palabras de tablas, indicadores y títulos de figuras")}>{t("tablas")}</th>
          </tr>
        </thead>
        <tbody>
          {outline.sections.map((s, i) => (
            <tr key={i} title={s.title}>{line(<span className={cx(s.level > 1 && "pl-3")}>{s.title}</span>, s.words, s.tables)}</tr>
          ))}
          <tr className="border-t border-line">{line(t("Total"), outline.words, outline.tables, true)}</tr>
        </tbody>
      </table>
    </section>
  );
}

function Index({ items }: { items: Item[] }) {
  if (!items.length) return null;
  const list = (kind: Item["kind"]) => items.filter((i) => i.kind === kind);
  return (
    <section className="card overflow-hidden">
      <h3 className="border-b border-line px-3 py-1.5 font-semibold">{t("Figuras y tablas")}</h3>
      <ul className="max-h-[46vh] overflow-y-auto py-1 text-[12px]">
        {[...list("figure"), ...list("table")].map((i) => (
          <li key={i.block + i.key}>
            <button type="button" className="w-full truncate px-3 py-0.5 text-left hover:bg-hover" title={i.title} onClick={() => document.getElementById(i.block)?.scrollIntoView({ behavior: "smooth", block: "start" })}>
              <b className="font-semibold">{`${nameOf(i)} ${i.number}.`}</b> <span className="text-ink-2">{i.title}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Preview() {
  const project = useStore((s) => s.project);
  const restyled = useStore((s) => s.restyled);
  const [html, setHtml] = useState("");
  useEffect(() => {
    void attempt(async () => {
      await call("project_set", project);
      setHtml(await call<string>("report_html"));
    });
  }, [project, restyled]);
  return html ? <iframe title={t("Vista previa")} srcDoc={html} className="h-full w-full border-0 bg-white" /> : null;
}

export function Informes() {
  const blocks = useStore((s) => s.project.report);
  const name = useStore((s) => s.project.name);
  const notes = useStore((s) => s.project.notes);
  const preview = useStore((s) => s.preview);
  const outline = useOutline();
  const [drag, setDrag] = useState<number | null>(null);
  const [over, setOver] = useState<number | null>(null);
  if (preview && blocks.length) return <Preview />;
  const move = (from: number, to: number) => {
    if (from === to || to < 0 || to >= blocks.length) return;
    const b = [...blocks];
    b.splice(to, 0, ...b.splice(from, 1));
    setBlocks(b);
  };
  const change = (id: string, c: Partial<ReportBlock>) => setBlocks(useStore.getState().project.report.map((b) => (b.id === id ? ({ ...b, ...c } as ReportBlock) : b)));
  return (
    <div className="@container p-4">
      <div className="mx-auto max-w-[1180px] @4xl:grid @4xl:grid-cols-[minmax(0,1fr)_260px] @4xl:gap-4">
        <div className="min-w-0">
          <div className="card mb-3 px-5 py-4">
            <TextBlock heading value={name} placeholder={t("Título del informe")} onChange={(v) => v.trim() && updateProject({ name: v.trim() })} />
            <TextBlock value={notes} placeholder={t("Introducción o notas del informe")} onChange={(v) => updateProject({ notes: v })} />
          </div>
          <PageSetup />
          {blocks.length === 0 ? (
            <div className="card mb-3">
              <Empty icon={NotebookText} title={t("El informe está vacío")}>{t("Ejecuta un análisis y pulsa «Fijar en informe», o añade apartados y notas desde la cinta.")}</Empty>
            </div>
          ) : (
            blocks.map((b, i) => (
              <article
                key={b.id}
                id={b.id}
                className={cx("card mb-3 flex scroll-mt-3", drag === i && "opacity-50", over === i && drag !== null && drag !== i && "!border-accent")}
                onDragOver={(e) => {
                  e.preventDefault();
                  setOver(i);
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  if (drag !== null) move(drag, i);
                  setDrag(null);
                  setOver(null);
                }}
              >
                <div className="flex w-8 shrink-0 flex-col items-center gap-0.5 border-r border-line py-2">
                  <span draggable title={t("Arrastra para ordenar")} className="cursor-grab p-1 text-ink-3" onDragStart={(e) => { e.dataTransfer.effectAllowed = "move"; e.dataTransfer.setData("text/plain", b.id); setDrag(i); }} onDragEnd={() => { setDrag(null); setOver(null); }}>
                    <GripVertical size={14} aria-hidden />
                  </span>
                  <IconButton icon={ArrowUp} size={13} label={t("Subir bloque")} disabled={i === 0} onClick={() => move(i, i - 1)} />
                  <IconButton icon={ArrowDown} size={13} label={t("Bajar bloque")} disabled={i === blocks.length - 1} onClick={() => move(i, i + 1)} />
                  <IconButton icon={Trash2} size={13} label={t("Quitar bloque")} onClick={() => setBlocks(blocks.filter((_, k) => k !== i))} />
                </div>
                <div className="min-w-0 flex-1 px-4 py-3">
                  {b.type === "result" && (
                    <>
                      <ResultBlock key={b.result_id} block={b} items={outline?.items.filter((x) => x.block === b.id) ?? []} onChange={(c) => change(b.id, c)} />
                      <TextBlock value={b.comment} placeholder={t("Comentario")} onChange={(comment) => change(b.id, { comment })} />
                    </>
                  )}
                  {b.type === "image" && <ImageBlock block={b} item={outline?.items.find((x) => x.block === b.id)} onChange={(c) => change(b.id, c)} />}
                  {b.type === "note" && <TextBlock value={b.text} placeholder={t("Escribe una nota")} onChange={(text) => change(b.id, { text })} />}
                  {b.type === "heading" && (
                    <div className="flex items-center gap-2">
                      <TextBlock heading small={b.level > 1} value={b.text} placeholder={t("Apartado")} onChange={(text) => change(b.id, { text })} />
                      <Select label={t("Nivel del apartado")} className="!w-32 shrink-0" value={String(b.level ?? 1)} options={[["1", t("Apartado")], ["2", t("Subapartado")]]} onChange={(v) => change(b.id, { level: Number(v) })} />
                    </div>
                  )}
                </div>
              </article>
            ))
          )}
          <div className="mb-3 flex justify-center gap-2">
            <Button icon={Heading} onClick={addHeading}>{t("Apartado")}</Button>
            <Button icon={StickyNote} onClick={addNote}>{t("Nota")}</Button>
            <Button icon={ImagePlus} onClick={() => void attempt(addImages)}>{t("Imagen")}</Button>
          </div>
        </div>
        {outline && blocks.length > 0 && (
          <aside className="min-w-0 @4xl:sticky @4xl:top-4 @4xl:self-start">
            <Words outline={outline} />
            <Index items={outline.items} />
          </aside>
        )}
      </div>
    </div>
  );
}
