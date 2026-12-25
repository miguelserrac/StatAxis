import { ChevronDown, ChevronUp, CircleCheck, CircleX } from "lucide-react";
import { useEffect, useRef } from "react";
import { locale, t } from "../lib/i18n";
import { clock, megabytes, num, rowsText } from "../lib/format";
import { activeDataset, attempt, openResult, releaseMemory, useStore, type DrawerTab } from "../lib/store";
import { RecipePanel } from "./RecipePanel";
import { DataGrid } from "./Grid";
import { cx, IconButton, Tabs } from "./ui";

function Activity() {
  const list = useStore((s) => s.activity);
  if (!list.length) return <p className="p-4 text-ink-2">{t("Aquí aparecen las operaciones que pidan los clientes MCP externos conectados.")}</p>;
  return (
    <table className="w-full text-left">
      <thead className="sticky top-0 bg-subtle text-[11.5px] text-ink-2">
        <tr>
          {[t("Hora"), t("Herramienta"), t("Argumentos"), t("Respuesta"), "ms"].map((h) => (
            <th key={h} className="border-b border-line-strong px-3 py-1 font-semibold last:text-right">
              {h}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {[...list].reverse().map((e, i) => (
          <tr key={list.length - i} className="border-b border-line align-top">
            <td className="num whitespace-nowrap px-3 py-1 text-ink-3">{clock(e.at)}</td>
            <td className="num whitespace-nowrap px-3 py-1">
              <span className="flex items-center gap-1.5">
                {e.ok ? <CircleCheck size={13} className="text-ok" aria-label={t("Correcto")} /> : <CircleX size={13} className="text-bad" aria-label={t("Error")} />}
                {e.tool}
              </span>
            </td>
            <td className="num selectable max-w-80 truncate px-3 py-1 text-[11.5px] text-ink-2" title={JSON.stringify(e.arguments, null, 1).slice(0, 2000)}>
              {JSON.stringify(e.arguments)}
            </td>
            <td className="selectable px-3 py-1">
              {e.message}
              {e.result_id && (
                <button type="button" className="ml-2 text-accent hover:underline" onClick={() => void attempt(() => openResult(e.result_id!))}>{t("Abrir")}</button>
              )}
            </td>
            <td className="num px-3 py-1 text-right text-ink-3">{num(e.duration_ms, 0)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Log() {
  const list = useStore((s) => s.log);
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    void end.current?.scrollIntoView({ block: "nearest" });
  }, [list]);
  if (!list.length) return <p className="p-4 text-ink-2">{t("El registro está vacío.")}</p>;
  return (
    <div className="num selectable p-3 text-[11.5px] leading-relaxed">
      {list.map((l, i) => (
        <p key={i} className={cx(l.level === "error" && "text-bad", l.level === "warn" && "text-warn")}>
          <span className="mr-3 text-ink-3">{clock(l.at)}</span>
          {l.message}
        </p>
      ))}
      <div ref={end} />
    </div>
  );
}

export function Drawer() {
  const { drawer, drawerTab, activity, module } = useStore();
  const dataset = useStore(activeDataset);
  const tabs: { id: DrawerTab; label: string; count?: number }[] = [
    { id: "datos", label: t("Vista de datos") },
    { id: "receta", label: t("Receta de transformaciones"), count: dataset?.recipe.length },
    { id: "mcp", label: t("Actividad MCP"), count: activity.length },
    { id: "log", label: t("Log de ejecución") },
  ];
  return (
    <section aria-label={t("Panel inferior")} className={cx("flex shrink-0 flex-col border-t border-line bg-surface", drawer ? "h-[34%] min-h-52" : "h-[30px]")}>
      <header className="flex h-[30px] shrink-0 items-center justify-between border-b border-line bg-subtle pl-1 pr-1.5">
        <Tabs label={t("Panel inferior")} tabs={tabs} value={(drawer ? drawerTab : "") as DrawerTab} onChange={(drawerTab) => useStore.setState({ drawerTab, drawer: true })} />
        <IconButton icon={drawer ? ChevronDown : ChevronUp} label={drawer ? t("Ocultar panel (Ctrl+J)") : t("Mostrar panel (Ctrl+J)")} onClick={() => useStore.setState({ drawer: !drawer })} />
      </header>
      {drawer && (
        <div className="min-h-0 flex-1 overflow-auto">
          {drawerTab === "datos" && (!dataset ? <p className="p-4 text-ink-2">{t("Selecciona un conjunto de datos.")}</p> : module === "datos" ? <p className="p-4 text-ink-2">{t("Los datos ya se muestran en el área central.")}</p> : <DataGrid dataset={dataset} />)}
          {drawerTab === "receta" && <RecipePanel />}
          {drawerTab === "mcp" && <Activity />}
          {drawerTab === "log" && <Log />}
        </div>
      )}
    </section>
  );
}

export function StatusBar() {
  const { job, project, activity, settings, memory } = useStore();
  const dataset = useStore(activeDataset);
  const last = activity[activity.length - 1];
  return (
    <footer className="flex h-6 shrink-0 items-center gap-4 border-t border-line bg-subtle px-3 text-[11px] text-ink-2">
      <span role="status">{job ? t("Motor Rust: {}", job.message.toLowerCase()) : t("Motor Rust: listo")}</span>
      <span>{t("Semilla {}", project.seed)}</span>
      <span className="truncate">{dataset ? `${dataset.name} · ${rowsText(dataset.rows)}` : t("Sin datos activos")}</span>
      <span className="ml-auto truncate">{last ? t("Última llamada MCP: {} a las {}", last.tool, clock(last.at)) : t("Sin llamadas MCP")}</span>
      {/* The top bar shows it when there is room. */}
      <button type="button" className="num shrink-0 rounded-sm px-1 hover:bg-hover min-[1560px]:hidden" title={t("Datos en caché: {} de {}. Pulsa para liberarla.", megabytes(memory.cache), megabytes(memory.budget))} onClick={() => void attempt(releaseMemory)}>RAM {megabytes(memory.process)}</button>
      <span className="num shrink-0">{t("{} hilos", settings.threads)}</span>
      <span className="shrink-0">{locale()}</span>
    </footer>
  );
}
