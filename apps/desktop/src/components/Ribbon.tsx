import {
  ArrowDownAZ, BookmarkPlus, Columns2, CopyMinus, CopyPlus, Dices, Filter, Replace, Rows3, Search, Sigma, SquareFunction, TableProperties, ChevronDown, ChevronUp, Combine, FileDown, FileInput, FilePlus, FileSpreadsheet, FileText, FileType, FlaskConical, Eye, ImagePlus, FolderOpen, Heading, ListPlus, Pin, PinOff, Play, Printer,
  Redo2, RefreshCw, RotateCcw, Save, StickyNote, Table2, Undo2, type LucideIcon,
} from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { t } from "../lib/i18n";
import { COMPARABLE, FAMILIES, KIND_LABEL, METHODS, SAVES_COLUMNS, type RibbonItem } from "../lib/methods";
import {
  activeDataset, attempt, choose, currentRecord, emptyLinear, emptyRisk, exportReport, keep, kindOf, loadDataset, newProject, newTable, openProject, patch, pin, printReport, redoEdit, replaceDraft, run, saveProject, selectDataset, undoEdit, useStore, editColumn, exportTable, type Dialog, type ReportFormat,
} from "../lib/store";
import { addHeading, addImages, addNote } from "../modules/Informes";
import { importModel, openTemplate } from "../modules/Solver";
import { Button, Check, cx, IconButton, Popover } from "./ui";

/** Steps that make the ribbon narrower, in order. */
const STEPS = ["data-tight", "data-narrow", "data-icons"];

/** Applies as many steps as the contents need to fit in the window. */
function useFit(open: boolean) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const bar = ref.current;
    if (!bar) return;
    const fit = () => {
      STEPS.forEach((s) => bar.removeAttribute(s));
      for (const s of STEPS) {
        // The button at the end is pushed out when something does not fit.
        if (bar.lastElementChild!.getBoundingClientRect().right <= bar.getBoundingClientRect().right) return;
        bar.setAttribute(s, "");
      }
    };
    fit();
    const size = new ResizeObserver(fit);
    const content = new MutationObserver(fit);
    size.observe(bar);
    content.observe(bar, { childList: true, subtree: true, characterData: true });
    void document.fonts?.ready.then(fit);
    return () => { size.disconnect(); content.disconnect(); };
  }, [open]);
  return ref;
}

/** `compact` buttons are the first ones that keep only their icon. */
function Item({ icon: Icon, label, title, onClick, active, disabled, compact }: { icon: LucideIcon; label: string; title?: string; onClick: () => void; active?: boolean; disabled?: boolean; compact?: boolean }) {
  return (
    <button
      type="button"
      disabled={disabled}
      aria-pressed={active}
      title={title ?? label.replace(" ▾", "")}
      className={cx("flex h-[50px] min-w-[62px] flex-col items-center justify-center gap-1 rounded-md px-2 text-[11.5px] enabled:hover:bg-hover disabled:opacity-40 group-data-tight/ribbon:min-w-0 group-data-tight/ribbon:px-1.5 group-data-narrow/ribbon:px-1 group-data-narrow/ribbon:text-[11px]", active && "bg-accent-soft")}
      onClick={onClick}
    >
      <Icon size={17} strokeWidth={1.5} className={active ? "text-accent" : "text-ink-2"} aria-hidden />
      <span className={cx("whitespace-nowrap group-data-icons/ribbon:sr-only", compact && "group-data-tight/ribbon:sr-only")}>{label}</span>
    </button>
  );
}
const Group = ({ label, children, className }: { label: string; children: React.ReactNode; className?: string }) => (
  <div className={cx("flex shrink-0 flex-col border-r border-line px-2 last:border-0 group-data-narrow/ribbon:px-0.5", className)}>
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
      <Item icon={ListPlus} label={t("Plantillas")} active={open} onClick={() => setOpen(!open)} />
      <Popover open={open} onClose={() => setOpen(false)} width={340}>
        <ul className="max-h-[60vh] divide-y divide-line overflow-y-auto">
          {[...catalog.optimization_templates.map((t) => ({ ...t, run: () => openTemplate(t.id) })), { id: "markowitz", title: t("Cartera de Markowitz"), description: t("Pesos óptimos y frontera eficiente a partir de rentabilidades."), run: () => void attempt(markowitz) }].map((t) => (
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
  const items: [ReportFormat, string][] = [["docx", "Word (DOCX)"], ["html", t("HTML imprimible")], ["markdown", "Markdown"], ["json", t("JSON reproducible")], ["xlsx", "Excel (XLSX)"]];
  return (
    <div className="relative">
      <Item compact icon={FileDown} label={t("Exportar")} disabled={!record} active={open} onClick={() => setOpen(!open)} />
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

/** Analyses of one kind behind a single button. */
function Menu({ item, active, chosen }: { item: RibbonItem; active: boolean; chosen: (i: RibbonItem) => boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="relative">
      <Item icon={item.icon} label={`${item.label} ▾`} active={active || open} onClick={() => setOpen(!open)} />
      <Popover open={open} onClose={() => setOpen(false)} width={230}>
        {item.menu!.map((i) => (
          <button key={i.label} type="button" aria-pressed={chosen(i)} className={cx("flex w-full items-center gap-2.5 px-3 py-1.5 text-left hover:bg-hover", chosen(i) && "bg-accent-soft font-semibold")} onClick={() => { setOpen(false); if (i.dialog) useStore.setState({ dialog: i.dialog }); else choose(i.kind, i.preset); }}>
            <i.icon size={15} strokeWidth={1.5} className="shrink-0 text-ink-2" aria-hidden />
            {i.label}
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
    if (t[0] === "test" && kind === "stats.hypothesis_test") return ({ auto: ["auto"], t_welch: ["t_welch", "t_student", "t_paired"], anova: ["anova", "anova_welch"], kruskal_wallis: ["kruskal_wallis", "mann_whitney", "wilcoxon"], chi_square: ["chi_square", "fisher_exact"] } as Record<string, string[]>)[t[1]]?.includes(value);
    if (kind === "models.regression") return t[1] === "ols" ? ["ols", "wls"].includes(value) : ["ridge", "lasso", "elastic_net"].includes(value);
    return value === t[1];
  };
  const chosen = (i: RibbonItem) => !i.dialog && kind === i.kind && matches(i.preset);
  return (
    <>
      <Group label={KIND_LABEL[kind]}>
        <Button variant="primary" icon={Play} className="!h-9 !px-3.5" disabled={Boolean(s.job)} title={t("Ejecutar (Ctrl+Enter)")} onClick={() => void run()}>{t("Ejecutar")}<span className="num text-[10.5px] font-normal opacity-80 group-data-tight/ribbon:hidden">Ctrl+Enter</span>
        </Button>
      </Group>
      {FAMILIES[s.module]?.map((f) => (
        <Group key={f.label} label={f.label}>
          {f.items.map((i) => i.menu ? <Menu key={i.label} item={i} active={i.menu.some(chosen)} chosen={chosen} /> : (
            <Item key={i.label} icon={i.icon} label={i.label} active={chosen(i)} onClick={() => (i.dialog ? useStore.setState({ dialog: i.dialog }) : choose(i.kind, i.preset))} />
          ))}
        </Group>
      ))}
      {s.module === "riesgo" && (
        <Group label={t("Modelo")}>
          <Item icon={FlaskConical} label={t("Proyecto industrial")} onClick={() => { replaceDraft(kind, structuredClone(s.catalog.risk_template)); useStore.setState({ tab: "modelo", input: null }); }} />
          <Item icon={RotateCcw} label={t("Vaciar")} onClick={() => { replaceDraft(kind, emptyRisk()); useStore.setState({ tab: "modelo", input: null }); }} />
        </Group>
      )}
      {s.module === "solver" && (
        <Group label={t("Modelo")}>
          <Templates />
          <Item icon={FileInput} label={t("Importar")} onClick={() => void attempt(importModel)} />
          <Item icon={RotateCcw} label={t("Vaciar")} onClick={() => { replaceDraft("optim.linear", emptyLinear()); choose("optim.linear"); useStore.setState({ tab: "modelo" }); }} />
        </Group>
      )}
      {toggles.length > 0 && (
        // The inspector shows the same options.
        <Group label={t("Opciones")} className="group-data-narrow/ribbon:hidden">
          <span className="space-y-1 px-1">
            {toggles.map((f) => (
              <Check key={f.key} checked={Boolean(params[f.key])} onChange={(v) => patch(kind, { [f.key]: v })}>
                {f.label}
              </Check>
            ))}
          </span>
        </Group>
      )}
      <Group label={t("Resultado")}>
        <Item compact icon={pinned ? PinOff : Pin} label={pinned ? t("Desfijar") : t("Fijar en informe")} active={pinned} disabled={!record} onClick={() => pin(record!.id)} />
        <ExportMenu record={record} />
        {COMPARABLE.includes(kind) && <Item compact icon={CopyPlus} label={t("Conservar")} title={t("La próxima ejecución crea otro resultado y no sustituye a este")} active={Boolean(record && s.kept.includes(record.id))} disabled={!record} onClick={() => keep(record!.id)} />}
        {SAVES_COLUMNS.includes(kind) && <Item compact icon={TableProperties} label={t("Guardar en la tabla")} disabled={!record} onClick={() => useStore.setState({ dialog: "save_columns" })} />}
        <Item compact icon={BookmarkPlus} label={t("Guardar análisis")} onClick={() => useStore.setState({ dialog: "save_model" })} />
      </Group>
    </>
  );
}

export function Ribbon() {
  const module = useStore((s) => s.module);
  const open = useStore((s) => s.ribbon);
  const datasets = useStore((s) => s.datasets.length);
  const dataset = useStore(activeDataset);
  const blocks = useStore((s) => s.project.report.length);
  const preview = useStore((s) => s.preview);
  const busy = useStore((s) => Boolean(s.job));
  const bar = useFit(open);
  const dialog = (d: Dialog) => () => useStore.setState({ dialog: d });
  const analysis = ["estadistica", "experimentos", "calidad", "modelos", "negocio", "riesgo", "solver"].includes(module);
  const toggle = <IconButton icon={open ? ChevronUp : ChevronDown} label={open ? t("Contraer cinta") : t("Mostrar cinta")} className="ml-auto mr-2 self-end" onClick={() => useStore.setState({ ribbon: !open })} />;
  if (!open)
    return (
      <div className="mica relative z-10 flex h-8 shrink-0 items-center gap-2 border-b border-line pl-3">
        {analysis && (
          <Button variant="primary" icon={Play} disabled={busy} className="!h-6" onClick={() => void run()}>{t("Ejecutar")}</Button>
        )}
        {toggle}
      </div>
    );
  return (
    <div ref={bar} role="toolbar" aria-label={t("Cinta de opciones")} className="group/ribbon mica relative z-10 flex h-[74px] shrink-0 items-stretch border-b border-line py-1 pl-1">
      {module === "inicio" && (
        <Group label={t("Proyecto")}>
          <Item icon={FilePlus} label={t("Nuevo")} onClick={() => void attempt(newProject)} />
          <Item icon={FolderOpen} label={t("Abrir")} onClick={() => void attempt(() => openProject())} />
          <Item icon={Save} label={t("Guardar")} onClick={() => void attempt(() => saveProject())} />
          <Item icon={FileDown} label={t("Guardar como")} onClick={() => void attempt(() => saveProject(true))} />
        </Group>
      )}
      {(module === "inicio" || module === "datos") && (
        <Group label={t("Datos")}>
          <Item icon={FileSpreadsheet} label={t("Importar")} onClick={dialog("import")} />
          <Item icon={Table2} label={t("Nueva tabla")} onClick={() => void attempt(newTable)} />
          {module === "datos" && <Item icon={Combine} label={t("Unir tablas")} disabled={datasets < 2} onClick={dialog("join")} />}
          {module === "datos" && <Item icon={RefreshCw} label={t("Receta")} disabled={!datasets} onClick={() => useStore.setState({ drawer: true, drawerTab: "receta" })} />}
        </Group>
      )}
      {module === "datos" && dataset && (
        <Group label={t("Edición")}>
          <Item icon={Undo2} label={t("Deshacer")} disabled={!dataset.undo} onClick={() => void attempt(() => undoEdit(dataset.id))} />
          <Item icon={Redo2} label={t("Rehacer")} disabled={!dataset.redo} onClick={() => void attempt(() => redoEdit(dataset.id))} />
          <Item icon={Search} label={t("Buscar")} onClick={dialog("find")} />
        </Group>
      )}
      {module === "datos" && dataset && (
        <Group label={t("Columnas")}>
          <Item icon={SquareFunction} label={t("Calculada")} onClick={() => editColumn("formula")} />
          <Item icon={Sigma} label={t("Transformar")} onClick={() => editColumn("transform")} />
          <Item icon={Replace} label={t("Recodificar")} onClick={() => editColumn("recode")} />
          <Item icon={Columns2} label={t("Dividir")} onClick={() => editColumn("split")} />
          <Item icon={Dices} label={t("Aleatoria")} onClick={dialog("random")} />
        </Group>
      )}
      {module === "datos" && dataset && (
        <Group label={t("Filas")}>
          <Item icon={ArrowDownAZ} label={t("Ordenar")} onClick={dialog("sort")} />
          <Item icon={Filter} label={t("Filtrar")} onClick={dialog("filter")} />
          <Item icon={CopyMinus} label={t("Duplicados")} onClick={dialog("dedupe")} />
          <Item icon={Rows3} label={t("Apilar")} onClick={dialog("reshape")} />
        </Group>
      )}
      {module === "datos" && dataset && (
        <Group label={t("Salida")}>
          <Item icon={FileDown} label={t("Exportar")} onClick={() => void attempt(() => exportTable(dataset))} />
        </Group>
      )}
      {analysis && <Analysis />}
      {module === "informes" && (
        <>
          <Group label={t("Añadir")}>
            <Item icon={Heading} label={t("Apartado")} onClick={addHeading} />
            <Item icon={StickyNote} label={t("Nota")} onClick={addNote} />
            <Item icon={ImagePlus} label={t("Imagen")} onClick={() => void attempt(addImages)} />
          </Group>
          <Group label={t("Ver")}>
            <Item icon={Eye} label={t("Vista previa")} active={preview} disabled={!blocks} onClick={() => useStore.setState({ preview: !preview })} />
          </Group>
          <Group label={t("Exportar")}>
            <Item icon={Printer} label={t("Imprimir o PDF")} disabled={!blocks} onClick={() => void attempt(printReport)} />
            <Item icon={FileType} label="Word" disabled={!blocks} onClick={() => void attempt(() => exportReport("docx"))} />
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
