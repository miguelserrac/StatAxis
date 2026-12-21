import {
  BookmarkPlus, ChevronDown, ChevronUp, Combine, FileDown, FileInput, FilePlus, FileSpreadsheet, FileText, FlaskConical, FolderOpen, Heading, ListPlus, Pin, PinOff, Play, Printer,
  RefreshCw, RotateCcw, Save, StickyNote, Table2, type LucideIcon,
} from "lucide-react";
import { useState } from "react";
import { FAMILIES, KIND_LABEL, METHODS } from "../lib/methods";
import {
  activeDataset, attempt, choose, currentRecord, emptyLinear, emptyRisk, exportReport, kindOf, loadDataset, newProject, openProject, patch, pin, printReport, replaceDraft, run, saveProject, selectDataset, useStore, type ReportFormat,
} from "../lib/store";
import { addHeading, addNote } from "../modules/Informes";
import { importModel, openTemplate } from "../modules/Solver";
import { Button, Check, cx, IconButton, Popover } from "./ui";

/** `compact` buttons keep only their icon in narrow windows. */
function Item({ icon: Icon, label, onClick, active, disabled, compact }: { icon: LucideIcon; label: string; onClick: () => void; active?: boolean; disabled?: boolean; compact?: boolean }) {
  return (
    <button
      type="button"
      disabled={disabled}
      aria-pressed={active}
      title={compact ? label : undefined}
      className={cx("flex h-[50px] min-w-[62px] flex-col items-center justify-center gap-1 rounded-md px-2 text-[11.5px] enabled:hover:bg-hover disabled:opacity-40 max-[1440px]:min-w-0 max-[1440px]:px-1.5", active && "bg-accent-soft")}
      onClick={onClick}
    >
      <Icon size={17} strokeWidth={1.5} className={active ? "text-accent" : "text-ink-2"} aria-hidden />
      <span className={cx("whitespace-nowrap", compact && "max-[1200px]:sr-only")}>{label}</span>
    </button>
  );
}
const Group = ({ label, children, className }: { label: string; children: React.ReactNode; className?: string }) => (
  <div className={cx("flex shrink-0 flex-col border-r border-line px-2 last:border-0 max-[1200px]:px-1", className)}>
    <div className="flex flex-1 items-center gap-0.5">{children}</div>
    <span className="pb-0.5 text-center text-[10.5px] text-ink-3">{label}</span>
  </div>
);

function Templates() {
  const catalog = useStore((s) => s.catalog);
  const [open, setOpen] = useState(false);
  const dataset = useStore(activeDataset);
  const markowitz = async () => {
    const has = useStore.getState().datasets.find((d) => d.source.type === "sample" && d.source.name === "activos_cartera");
    if (has) selectDataset(has.id);
    else if (!dataset || !dataset.columns.some((c) => c.kind === "number")) await loadDataset({ type: "sample", name: "activos_cartera" });
    choose("optim.portfolio");
  };
  return (
    <div className="relative">
      <Item icon={ListPlus} label="Plantillas" active={open} onClick={() => setOpen(!open)} />
      <Popover open={open} onClose={() => setOpen(false)} width={340}>
        <ul className="max-h-[60vh] divide-y divide-line overflow-y-auto">
          {[...catalog.optimization_templates.map((t) => ({ ...t, run: () => openTemplate(t.id) })), { id: "markowitz", title: "Cartera de Markowitz", description: "Pesos óptimos y frontera eficiente a partir de rentabilidades.", run: () => void attempt(markowitz) }].map((t) => (
            <li key={t.id}>
              <button type="button" className="w-full px-3 py-2 text-left hover:bg-hover" onClick={() => { setOpen(false); t.run(); }}>
                <b className="block font-semibold">{t.title}</b>
                <span className="text-[11.5px] text-ink-2">{t.description}</span>
              </button>
            </li>
          ))}
        </ul>
      </Popover>
    </div>
  );
}

function ExportMenu({ record }: { record: ReturnType<typeof currentRecord> }) {
  const [open, setOpen] = useState(false);
  const items: [ReportFormat, string][] = [["html", "HTML imprimible"], ["markdown", "Markdown"], ["json", "JSON reproducible"], ["xlsx", "Excel (XLSX)"]];
  return (
    <div className="relative">
      <Item compact icon={FileDown} label="Exportar" disabled={!record} active={open} onClick={() => setOpen(!open)} />
      <Popover open={open} onClose={() => setOpen(false)} width={180}>
        {items.map(([f, l]) => (
          <button key={f} type="button" className="block w-full px-3 py-1.5 text-left hover:bg-hover" onClick={() => { setOpen(false); void attempt(() => exportReport(f, record!)); }}>
            {l}
          </button>
        ))}
      </Popover>
    </div>
  );
}

function Analysis() {
  const s = useStore();
  const kind = kindOf(s)!;
  const record = currentRecord(s);
  const params = s.drafts[kind] ?? {};
  const pinned = Boolean(record && s.project.report.some((b) => b.type === "result" && b.result_id === record.id));
  const toggles = METHODS[kind]?.fields.filter((f) => f.ribbon && (!f.when || f.when(params))) ?? [];
  const matches = (preset?: object) => {
    if (!preset) return true;
    const t = Object.entries(preset)[0];
    const value = params[t[0]];
    if (t[0] === "test") return ({ auto: ["auto"], t_welch: ["t_welch", "t_student", "t_paired"], anova: ["anova", "anova_welch"], kruskal_wallis: ["kruskal_wallis", "mann_whitney", "wilcoxon"], chi_square: ["chi_square", "fisher_exact"] } as Record<string, string[]>)[t[1]]?.includes(value);
    if (kind === "models.regression") return t[1] === "ols" ? ["ols", "wls"].includes(value) : ["ridge", "lasso", "elastic_net"].includes(value);
    return value === t[1];
  };
  return (
    <>
      <Group label={KIND_LABEL[kind]}>
        <Button variant="primary" icon={Play} className="!h-9 !px-3.5" disabled={Boolean(s.job)} title="Ejecutar (Ctrl+Enter)" onClick={() => void run()}>
          Ejecutar
          <span className="num text-[10.5px] font-normal opacity-80 max-[1400px]:hidden">Ctrl+Enter</span>
        </Button>
      </Group>
      {FAMILIES[s.module]?.map((f) => (
        <Group key={f.label} label={f.label}>
          {f.items.map((i) => (
            <Item key={i.label} icon={i.icon} label={i.label} active={kind === i.kind && matches(i.preset)} onClick={() => choose(i.kind, i.preset)} />
          ))}
        </Group>
      ))}
      {s.module === "riesgo" && (
        <Group label="Modelo">
          <Item icon={FlaskConical} label="Proyecto industrial" onClick={() => { replaceDraft(kind, structuredClone(s.catalog.risk_template)); useStore.setState({ tab: "modelo", input: null }); }} />
          <Item icon={RotateCcw} label="Vaciar" onClick={() => { replaceDraft(kind, emptyRisk()); useStore.setState({ tab: "modelo", input: null }); }} />
        </Group>
      )}
      {s.module === "solver" && (
        <Group label="Modelo">
          <Templates />
          <Item icon={FileInput} label="Importar" onClick={() => void attempt(importModel)} />
          <Item icon={RotateCcw} label="Vaciar" onClick={() => { replaceDraft("optim.linear", emptyLinear()); choose("optim.linear"); useStore.setState({ tab: "modelo" }); }} />
        </Group>
      )}
      {toggles.length > 0 && (
        // The inspector shows the same options.
        <Group label="Opciones" className="max-[1200px]:hidden">
          <span className="space-y-1 px-1">
            {toggles.map((f) => (
              <Check key={f.key} checked={Boolean(params[f.key])} onChange={(v) => patch(kind, { [f.key]: v })}>
                {f.label}
              </Check>
            ))}
          </span>
        </Group>
      )}
      <Group label="Resultado">
        <Item compact icon={pinned ? PinOff : Pin} label={pinned ? "Desfijar" : "Fijar en informe"} active={pinned} disabled={!record} onClick={() => pin(record!.id)} />
        <ExportMenu record={record} />
        <Item compact icon={BookmarkPlus} label="Guardar análisis" onClick={() => useStore.setState({ dialog: "save_model" })} />
      </Group>
    </>
  );
}

export function Ribbon() {
  const module = useStore((s) => s.module);
  const open = useStore((s) => s.ribbon);
  const datasets = useStore((s) => s.datasets.length);
  const blocks = useStore((s) => s.project.report.length);
  const busy = useStore((s) => Boolean(s.job));
  const dialog = (d: "import" | "samples" | "join") => () => useStore.setState({ dialog: d });
  const analysis = ["estadistica", "modelos", "riesgo", "solver"].includes(module);
  const toggle = <IconButton icon={open ? ChevronUp : ChevronDown} label={open ? "Contraer cinta" : "Mostrar cinta"} className="ml-auto mr-2 self-end" onClick={() => useStore.setState({ ribbon: !open })} />;
  if (!open)
    return (
      <div className="mica relative z-10 flex h-8 shrink-0 items-center gap-2 border-b border-line pl-3">
        {analysis && (
          <Button variant="primary" icon={Play} disabled={busy} className="!h-6" onClick={() => void run()}>
            Ejecutar
          </Button>
        )}
        {toggle}
      </div>
    );
  return (
    <div role="toolbar" aria-label="Cinta de opciones" className="mica relative z-10 flex h-[74px] shrink-0 items-stretch border-b border-line py-1 pl-1">
      {module === "inicio" && (
        <Group label="Proyecto">
          <Item icon={FilePlus} label="Nuevo" onClick={() => void attempt(newProject)} />
          <Item icon={FolderOpen} label="Abrir" onClick={() => void attempt(() => openProject())} />
          <Item icon={Save} label="Guardar" onClick={() => void attempt(() => saveProject())} />
          <Item icon={FileDown} label="Guardar como" onClick={() => void attempt(() => saveProject(true))} />
        </Group>
      )}
      {(module === "inicio" || module === "datos") && (
        <Group label="Datos">
          <Item icon={FileSpreadsheet} label="Importar" onClick={dialog("import")} />
          <Item icon={Table2} label="Muestras" onClick={dialog("samples")} />
          {module === "datos" && <Item icon={Combine} label="Unir tablas" disabled={datasets < 2} onClick={dialog("join")} />}
          {module === "datos" && <Item icon={RefreshCw} label="Transformar" disabled={!datasets} onClick={() => useStore.setState({ drawer: true, drawerTab: "receta" })} />}
        </Group>
      )}
      {analysis && <Analysis />}
      {module === "informes" && (
        <>
          <Group label="Añadir">
            <Item icon={Heading} label="Apartado" onClick={addHeading} />
            <Item icon={StickyNote} label="Nota" onClick={addNote} />
          </Group>
          <Group label="Exportar">
            <Item icon={Printer} label="Imprimir o PDF" disabled={!blocks} onClick={() => void attempt(printReport)} />
            <Item icon={FileText} label="HTML" disabled={!blocks} onClick={() => void attempt(() => exportReport("html"))} />
            <Item icon={FileText} label="Markdown" disabled={!blocks} onClick={() => void attempt(() => exportReport("markdown"))} />
            <Item icon={FileText} label="JSON" disabled={!blocks} onClick={() => void attempt(() => exportReport("json"))} />
            <Item icon={FileSpreadsheet} label="Excel" disabled={!blocks} onClick={() => void attempt(() => exportReport("xlsx"))} />
          </Group>
        </>
      )}
      {toggle}
    </div>
  );
}
