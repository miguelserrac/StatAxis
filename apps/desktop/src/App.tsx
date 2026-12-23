import { LineChart, PanelLeftOpen, PanelRightOpen, Play, X } from "lucide-react";
import { Component, useEffect, type ReactNode } from "react";
import { t } from "./lib/i18n";
import { Drawer, StatusBar } from "./components/Bottom";
import { ImportDialog, JoinDialog, Palette, SamplesDialog, SaveModelDialog, SettingsDialog, ShortcutsDialog, RecoveryDialog } from "./components/Dialogs";
import { DataTools } from "./components/DataTools";
import { ResultView } from "./components/ResultView";
import { Ribbon } from "./components/Ribbon";
import { Explorer, Inspector } from "./components/Side";
import { Topbar } from "./components/Topbar";
import { Button, cx, Empty, IconButton, Tabs } from "./components/ui";
import { num } from "./lib/format";
import { isWhatIf } from "./lib/business";
import { KIND_LABEL, NEEDS_DATA } from "./lib/methods";
import { activeDataset, attempt, cancelRun, currentRecord, dismiss, exportReport, kindOf, run, saveProject, start, toast, useStore, type Tab } from "./lib/store";
import { Datos } from "./modules/Datos";
import { Informes } from "./modules/Informes";
import { Inicio } from "./modules/Inicio";
import { WhatIfEditor } from "./modules/Negocio";
import { RiskEditor } from "./modules/Riesgo";
import { LinearEditor, ScenarioEditor } from "./modules/Solver";

/** A failure while painting one result must not take the window down. */
class Guard extends Component<{ id: string; children: ReactNode }, { error: string | null }> {
  state = { error: null as string | null };
  static getDerivedStateFromError(e: Error) {
    return { error: e.message };
  }
  componentDidUpdate(before: { id: string }) {
    if (before.id !== this.props.id && this.state.error) this.setState({ error: null });
  }
  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div role="alert" className="m-4 rounded-lg border border-line bg-bad-soft p-4 text-bad">
        <p className="font-semibold">{t("No se pudo mostrar esta vista.")}</p>
        <p>{this.state.error}</p>
        <Button className="mt-2" onClick={() => this.setState({ error: null })}>{t("Volver a intentarlo")}</Button>
      </div>
    );
  }
}

function Analysis() {
  const kind = useStore(kindOf)!;
  const record = useStore(currentRecord);
  const tab = useStore((s) => s.tab);
  const dataset = useStore(activeDataset);
  const builder = kind === "risk.monte_carlo" || kind === "optim.linear" || kind === "optim.scenarios" || isWhatIf(kind);
  const tabs: { id: Tab; label: string }[] = [
    ...(builder ? [{ id: "modelo" as Tab, label: t("Modelo") }] : []),
    { id: "resumen", label: t("Resumen y Gráficos") },
    { id: "diagnosticos", label: t("Diagnósticos") },
    { id: "tablas", label: t("Tablas") },
    { id: "validacion", label: t("Validación") },
  ];
  const view = tab === "modelo" && !builder ? "resumen" : tab;
  return (
    <>
      <div className="flex h-[33px] shrink-0 items-center border-b border-line bg-surface px-2">
        <Tabs label={t("Vistas del análisis")} tabs={tabs} value={view} onChange={(tab) => useStore.setState({ tab })} />
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {view === "modelo" ? (
          isWhatIf(kind) ? <WhatIfEditor /> : kind === "risk.monte_carlo" ? <RiskEditor /> : kind === "optim.scenarios" ? <ScenarioEditor /> : <LinearEditor />
        ) : record ? (
          <ResultView record={record} />
        ) : (
          <Empty icon={LineChart} title={KIND_LABEL[kind]}>
            <p className="mb-3">
              {builder ? t("Define el modelo y ejecútalo para ver aquí los resultados.") : NEEDS_DATA(kind) && !dataset ? t("Este análisis necesita un conjunto de datos.") : dataset ? t("Revisa la configuración del panel derecho para {} y ejecuta el análisis.", dataset.name) : t("Revisa la configuración del panel derecho y ejecuta el análisis.")}
            </p>
            {builder ? (
              <Button variant="primary" onClick={() => useStore.setState({ tab: "modelo" })}>{t("Ir al modelo")}</Button>
            ) : NEEDS_DATA(kind) && !dataset ? (
              <Button variant="primary" onClick={() => useStore.setState({ dialog: "import" })}>{t("Importar datos")}</Button>
            ) : (
              <Button variant="primary" icon={Play} onClick={() => void run()}>{t("Ejecutar")}</Button>
            )}
          </Empty>
        )}
      </div>
    </>
  );
}

function Progress() {
  const job = useStore((s) => s.job);
  if (!job) return null;
  return (
    <div className="card enter absolute left-1/2 top-3 z-20 w-80 -translate-x-1/2 px-3 py-2.5 shadow-[0_6px_20px_rgba(0,0,0,0.13)] [animation-delay:150ms] [animation-fill-mode:backwards]">
      <div className="flex items-center justify-between gap-3">
        <span className="truncate font-semibold">{KIND_LABEL[job.kind]}</span>
        <Button variant="danger" onClick={cancelRun}>{t("Cancelar")}</Button>
      </div>
      <div role="progressbar" aria-label={t("Progreso")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(job.fraction * 100)} className="mt-2 h-1 overflow-hidden rounded-sm bg-hover">
        <div className="h-full bg-accent transition-[width]" style={{ width: `${Math.max(3, job.fraction * 100)}%` }} />
      </div>
      <p className="mt-1 flex justify-between text-[11.5px] text-ink-2">
        <span className="truncate">{job.message}</span>
        <span className="num">{num(job.fraction * 100, 0)} %</span>
      </p>
    </div>
  );
}

function Toasts() {
  const toasts = useStore((s) => s.toasts);
  return (
    <div aria-live="polite" className="pointer-events-none fixed bottom-9 right-3 z-50 flex w-80 flex-col gap-2">
      {toasts.map((n) => (
        <div key={n.id} role={n.tone === "error" ? "alert" : "status"} className={cx("card enter pointer-events-auto flex items-start gap-2 border-l-[3px] py-2 pl-3 pr-1.5 shadow-[0_4px_14px_rgba(0,0,0,0.1)]", n.tone === "error" ? "border-l-bad" : n.tone === "ok" ? "border-l-ok" : "border-l-accent")}>
          <div className="selectable min-w-0 flex-1">
            <p className="break-words">{n.text}</p>
            {n.hint && <p className="break-words text-[11.5px] text-ink-2">{n.hint}</p>}
            {n.action && (
              <button type="button" className="mt-0.5 font-semibold text-accent hover:underline" onClick={() => { dismiss(n.id); n.action!.run(); }}>
                {n.action.label}
              </button>
            )}
          </div>
          <IconButton icon={X} label={t("Cerrar aviso")} size={13} onClick={() => dismiss(n.id)} />
        </div>
      ))}
    </div>
  );
}

function shortcuts(e: KeyboardEvent) {
  if (e.key === "F9" && !e.ctrlKey && !e.altKey && !e.shiftKey) {
    e.preventDefault();
    const s = useStore.getState();
    if (s.dialog) return;
    if (currentRecord(s)?.dataset_id) useStore.setState({ dialog: "save_columns" });
    else toast({ tone: "info", text: t("Abre primero un resultado calculado con una tabla.") });
    return;
  }
  if (e.ctrlKey && !e.altKey && !e.shiftKey && ["f", "h"].includes(e.key.toLowerCase())) {
    e.preventDefault();
    const s = useStore.getState();
    if (!s.dialog && s.module === "datos" && activeDataset(s)) useStore.setState({ dialog: "find" });
    return;
  }
  if (!e.ctrlKey || e.altKey || e.shiftKey) return;
  const s = useStore.getState();
  const actions: Record<string, () => void> = {
    k: () => useStore.setState({ dialog: s.dialog === "palette" ? null : "palette" }),
    enter: () => {
      // Fields commit their text when they lose focus.
      (document.activeElement as HTMLElement | null)?.blur();
      setTimeout(() => void run(), 0);
    },
    s: () => {
      (document.activeElement as HTMLElement | null)?.blur();
      setTimeout(() => void attempt(() => saveProject()), 0);
    },
    e: () => void attempt(() => exportReport("html")),
    b: () => {
      const visible = s.explorer || s.inspector;
      useStore.setState({ explorer: !visible, inspector: !visible });
    },
    j: () => useStore.setState({ drawer: !s.drawer }),
  };
  const action = actions[e.key.toLowerCase()];
  if (!action) return;
  e.preventDefault();
  if (!s.dialog || (e.key.toLowerCase() === "k" && s.dialog === "palette")) action();
}

export function App() {
  const { ready, failure, module, explorer, inspector, dialog } = useStore();
  const kind = useStore(kindOf);
  const current = useStore((s) => currentRecord(s)?.id);
  useEffect(() => {
    void start();
    addEventListener("keydown", shortcuts);
    return () => removeEventListener("keydown", shortcuts);
  }, []);
  if (failure)
    return (
      <div role="alert" className="flex h-full flex-col items-center justify-center gap-2 p-8 text-center">
        <p className="text-[15px] font-semibold">{t("StatAxis no pudo iniciarse")}</p>
        <p className="selectable text-ink-2">{failure}</p>
      </div>
    );
  if (!ready) return <div className="h-full bg-app" aria-busy="true" />;
  const analysis = ["estadistica", "experimentos", "calidad", "modelos", "negocio", "riesgo", "solver"].includes(module);
  const hasInspector = analysis || module === "datos";
  return (
    <div className="flex h-full flex-col">
      <Topbar />
      <Ribbon />
      <div className="flex min-h-0 flex-1">
        {explorer ? <Explorer /> : <Rail side="left" onClick={() => useStore.setState({ explorer: true })} />}
        <div className="flex min-w-0 flex-1 flex-col">
          <main className="relative flex min-h-0 flex-1 flex-col">
            <Progress />
            <Guard id={`${module}/${kind}/${current}`}>
              {analysis ? <Analysis /> : <div className="min-h-0 flex-1 overflow-y-auto">{module === "inicio" ? <Inicio /> : module === "datos" ? <Datos /> : <Informes />}</div>}
            </Guard>
          </main>
          <Drawer />
        </div>
        {hasInspector && (inspector ? <Inspector /> : <Rail side="right" onClick={() => useStore.setState({ inspector: true })} />)}
      </div>
      <StatusBar />
      {dialog === "import" && <ImportDialog />}
      {dialog === "samples" && <SamplesDialog />}
      {dialog === "join" && <JoinDialog />}
      {dialog === "settings" && <SettingsDialog />}
      {dialog === "save_model" && <SaveModelDialog />}
      {dialog === "shortcuts" && <ShortcutsDialog />}
      {dialog === "recovery" && <RecoveryDialog />}
      {dialog === "palette" && <Palette />}
      <DataTools />
      <Toasts />
    </div>
  );
}

const Rail = ({ side, onClick }: { side: "left" | "right"; onClick: () => void }) => (
  <div className={cx("flex w-8 shrink-0 justify-center border-line bg-surface pt-1", side === "left" ? "border-r" : "border-l")}>
    <IconButton icon={side === "left" ? PanelLeftOpen : PanelRightOpen} label={side === "left" ? t("Mostrar explorador") : t("Mostrar inspector")} onClick={onClick} />
  </div>
);
