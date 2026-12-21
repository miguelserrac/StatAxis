import { ChartNoAxesCombined, Dices, FileSpreadsheet, FolderOpen, Scale, Table2, TrendingUp } from "lucide-react";
import { Button } from "../components/ui";
import { attempt, choose, loadDataset, openProject, replaceDraft, useStore } from "../lib/store";
import { openTemplate } from "./Solver";

export function Inicio() {
  const samples = useStore((s) => s.catalog.samples);
  const recent = useStore((s) => s.settings.recent);
  const version = useStore((s) => s.catalog.version);
  const starts = [
    { icon: Scale, title: "Comparar grupos", text: "Elige el contraste según los supuestos.", run: () => choose("stats.hypothesis_test", { test: "auto" }) },
    { icon: TrendingUp, title: "Ajustar una regresión", text: "Coeficientes, diagnóstico y predicción.", run: () => choose("models.regression") },
    { icon: Dices, title: "Medir el riesgo de una inversión", text: "VAN y TIR con incertidumbre.", run: () => { replaceDraft("risk.monte_carlo", structuredClone(useStore.getState().catalog.risk_template)); choose("risk.monte_carlo"); } },
    { icon: ChartNoAxesCombined, title: "Optimizar un plan", text: "Reparto de recursos con restricciones.", run: () => openTemplate(useStore.getState().catalog.optimization_templates[0].id) },
  ];
  return (
    <div className="mx-auto max-w-[960px] px-6 py-7">
      <h1 className="text-[22px] font-semibold leading-tight">StatAxis</h1>
      <p className="mb-5 text-ink-2">Estadística, modelos, riesgo y optimización en este equipo. Versión {version}.</p>
      <div className="mb-7 flex gap-2">
        <Button variant="primary" icon={FileSpreadsheet} onClick={() => useStore.setState({ dialog: "import" })}>
          Importar datos
        </Button>
        <Button icon={FolderOpen} onClick={() => void attempt(() => openProject())}>
          Abrir proyecto
        </Button>
      </div>
      <div className="grid gap-x-8 gap-y-6 md:grid-cols-2">
        <section>
          <h2 className="mb-1.5 text-[13.5px] font-semibold">Empezar por un objetivo</h2>
          <ul className="card divide-y divide-line overflow-hidden">
            {starts.map((s) => (
              <li key={s.title}>
                <button type="button" className="flex w-full items-center gap-3 px-3 py-2.5 text-left hover:bg-hover" onClick={s.run}>
                  <s.icon size={18} strokeWidth={1.5} className="shrink-0 text-accent" aria-hidden />
                  <span>
                    <b className="block font-semibold">{s.title}</b>
                    <span className="text-ink-2">{s.text}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
          {recent.length > 0 && (
            <>
              <h2 className="mb-1.5 mt-6 text-[13.5px] font-semibold">Proyectos recientes</h2>
              <ul className="card divide-y divide-line overflow-hidden">
                {recent.map((p) => (
                  <li key={p}>
                    <button type="button" className="block w-full px-3 py-2 text-left hover:bg-hover" onClick={() => void attempt(() => openProject(p))}>
                      <b className="block truncate font-semibold">{p.split(/[\\/]/).pop()}</b>
                      <span className="block truncate text-[11.5px] text-ink-3">{p}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
        </section>
        <section>
          <h2 className="mb-1.5 text-[13.5px] font-semibold">Datos de muestra</h2>
          <ul className="card divide-y divide-line overflow-hidden">
            {samples.map((s) => (
              <li key={s.name}>
                <button type="button" className="flex w-full items-start gap-3 px-3 py-2.5 text-left hover:bg-hover" onClick={() => void attempt(() => loadDataset({ type: "sample", name: s.name }))}>
                  <Table2 size={18} strokeWidth={1.5} className="mt-0.5 shrink-0 text-ink-3" aria-hidden />
                  <span>
                    <b className="block font-semibold">{s.title}</b>
                    <span className="text-ink-2">{s.description}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      </div>
    </div>
  );
}
