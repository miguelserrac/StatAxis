import { FilePlus2, FileSpreadsheet, FolderOpen } from "lucide-react";
import { t } from "../lib/i18n";
import { attempt, newProject, openProject, useStore } from "../lib/store";

export function Inicio() {
  const recent = useStore((s) => s.settings.recent);
  const version = useStore((s) => s.catalog.version);
  const starts = [
    { icon: FilePlus2, title: t("Nuevo proyecto en blanco"), text: t("Una tabla vacía para escribir o pegar datos."), run: () => void attempt(newProject) },
    { icon: FileSpreadsheet, title: t("Importar datos"), text: t("CSV, Excel, Parquet o SQLite."), run: () => useStore.setState({ dialog: "import" }) },
    { icon: FolderOpen, title: t("Abrir proyecto"), text: t("Un archivo .stataxis guardado."), run: () => void attempt(() => openProject()) },
  ];
  return (
    <div className="mx-auto max-w-[760px] px-6 pb-8 pt-[9vh]">
      <h1 className="text-[22px] font-semibold leading-tight">StatAxis</h1>
      <p className="mb-6 text-ink-2">{t("Estadística, modelos, riesgo y optimización en este equipo. Versión {}.", version)}</p>
      <div className="grid gap-3 sm:grid-cols-3">
        {starts.map((s) => (
          <button key={s.title} type="button" className="card flex flex-col items-start gap-2 p-4 text-left hover:bg-hover" onClick={s.run}>
            <s.icon size={22} strokeWidth={1.5} className="text-accent" aria-hidden />
            <b className="font-semibold">{s.title}</b>
            <span className="text-ink-2">{s.text}</span>
          </button>
        ))}
      </div>
      {recent.length > 0 && (
        <section className="mt-8">
          <h2 className="mb-1.5 text-[13.5px] font-semibold">{t("Proyectos recientes")}</h2>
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
        </section>
      )}
      <button type="button" className="mt-6 text-[11.5px] text-ink-3 hover:text-accent hover:underline" onClick={() => useStore.setState({ dialog: "samples" })}>{t("Probar con datos de muestra")}</button>
    </div>
  );
}
