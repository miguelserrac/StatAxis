import { ArrowDown, ArrowUp, GripVertical, Heading, NotebookText, StickyNote, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { ChartView } from "../components/Charts";
import { Kpis } from "../components/ResultView";
import { Button, cx, Empty, IconButton } from "../components/ui";
import { call } from "../lib/api";
import { attempt, newId, openResult, updateProject, useStore } from "../lib/store";
import type { ReportBlock, ResultRecord } from "../lib/types";

const setBlocks = (report: ReportBlock[]) => updateProject({ report });
export const addHeading = () => setBlocks([...useStore.getState().project.report, { type: "heading", id: newId("b"), text: "Nuevo apartado" }]);
export const addNote = () => setBlocks([...useStore.getState().project.report, { type: "note", id: newId("b"), text: "" }]);

function ResultBlock({ id }: { id: string }) {
  const [record, setRecord] = useState<ResultRecord | null>(useStore.getState().records[id] ?? null);
  const [missing, setMissing] = useState(false);
  useEffect(() => {
    if (!record) call<ResultRecord>("result", { id }).then(setRecord, () => setMissing(true));
  }, [id]);
  if (missing) return <p className="text-bad">El resultado ya no está en el proyecto. Quita este bloque o vuelve a ejecutar el análisis.</p>;
  if (!record) return <div className="h-40" />;
  const chart = record.charts.find((c) => c.section === "summary");
  return (
    <>
      <button type="button" className="text-left text-[14px] font-semibold hover:underline" title="Abrir el análisis" onClick={() => void attempt(() => openResult(id))}>
        {record.title}
      </button>
      <p className="mb-2 text-ink-2">{record.subtitle}</p>
      <Kpis metrics={record.metrics.slice(0, 6)} />
      {chart && <ChartView chart={chart} height={230} />}
      <p className="selectable mt-1 leading-relaxed text-ink-2">{record.interpretation[0]}</p>
    </>
  );
}

function TextBlock({ value, onChange, heading, placeholder }: { value: string; onChange: (v: string) => void; heading?: boolean; placeholder: string }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const props = { value: text, placeholder, "aria-label": placeholder, onBlur: () => text !== value && onChange(text) };
  return heading ? (
    <input {...props} className="w-full rounded-sm bg-transparent px-1 text-[17px] font-semibold hover:bg-subtle" onChange={(e) => setText(e.target.value)} />
  ) : (
    <textarea {...props} rows={Math.min(14, Math.max(2, text.split("\n").length))} className="w-full resize-y rounded-sm bg-transparent px-1 leading-relaxed hover:bg-subtle" onChange={(e) => setText(e.target.value)} />
  );
}

export function Informes() {
  const blocks = useStore((s) => s.project.report);
  const name = useStore((s) => s.project.name);
  const notes = useStore((s) => s.project.notes);
  const [drag, setDrag] = useState<number | null>(null);
  const [over, setOver] = useState<number | null>(null);
  const move = (from: number, to: number) => {
    if (from === to || to < 0 || to >= blocks.length) return;
    const b = [...blocks];
    b.splice(to, 0, ...b.splice(from, 1));
    setBlocks(b);
  };
  const change = (i: number, c: Partial<ReportBlock>) => setBlocks(blocks.map((b, k) => (k === i ? ({ ...b, ...c } as ReportBlock) : b)));
  return (
    <div className="mx-auto max-w-[880px] p-4">
      <div className="card mb-3 px-5 py-4">
        <TextBlock heading value={name} placeholder="Título del informe" onChange={(v) => v.trim() && updateProject({ name: v.trim() })} />
        <TextBlock value={notes} placeholder="Introducción o notas del informe" onChange={(v) => updateProject({ notes: v })} />
      </div>
      {blocks.length === 0 ? (
        <div className="card">
          <Empty icon={NotebookText} title="El informe está vacío">
            Ejecuta un análisis y pulsa «Fijar en informe», o añade apartados y notas desde la cinta.
          </Empty>
        </div>
      ) : (
        blocks.map((b, i) => (
          <article
            key={b.id}
            className={cx("card mb-3 flex", drag === i && "opacity-50", over === i && drag !== null && drag !== i && "!border-accent")}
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
              <span draggable title="Arrastra para ordenar" className="cursor-grab p-1 text-ink-3" onDragStart={(e) => { e.dataTransfer.effectAllowed = "move"; e.dataTransfer.setData("text/plain", b.id); setDrag(i); }} onDragEnd={() => { setDrag(null); setOver(null); }}>
                <GripVertical size={14} aria-hidden />
              </span>
              <IconButton icon={ArrowUp} size={13} label="Subir bloque" disabled={i === 0} onClick={() => move(i, i - 1)} />
              <IconButton icon={ArrowDown} size={13} label="Bajar bloque" disabled={i === blocks.length - 1} onClick={() => move(i, i + 1)} />
              <IconButton icon={Trash2} size={13} label="Quitar bloque" onClick={() => setBlocks(blocks.filter((_, k) => k !== i))} />
            </div>
            <div className="min-w-0 flex-1 px-4 py-3">
              {b.type === "result" ? (
                <>
                  <ResultBlock key={b.result_id} id={b.result_id} />
                  <TextBlock value={b.comment} placeholder="Comentario" onChange={(comment) => change(i, { comment })} />
                </>
              ) : (
                <TextBlock heading={b.type === "heading"} value={b.text} placeholder={b.type === "heading" ? "Apartado" : "Escribe una nota"} onChange={(text) => change(i, { text })} />
              )}
            </div>
          </article>
        ))
      )}
      <div className="flex justify-center gap-2">
        <Button icon={Heading} onClick={addHeading}>
          Apartado
        </Button>
        <Button icon={StickyNote} onClick={addNote}>
          Nota
        </Button>
      </div>
    </div>
  );
}
