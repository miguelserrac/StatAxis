import { ChartNoAxesCombined, FileInput, Plus, Trash2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { locale, localized, t } from "../lib/i18n";
import { Button, Check, Empty, IconButton, Labeled, NumberInput, Panel, Select, TextInput } from "../components/ui";
import { call } from "../lib/api";
import { auto, display } from "../lib/format";
import { columnsOf } from "../lib/methods";
import { activeDataset, attempt, choose, currentRecord, emptyLinear, patch, replaceDraft, toast, useStore } from "../lib/store";
import type { Json } from "../lib/types";

const KIND = "optim.linear";
const edit = (c: Json) => patch(KIND, c);
export const useLinear = () => useStore((s) => s.drafts[KIND]) ?? emptyLinear();
const RELATIONS: [string, string][] = [["<=", "≤"], [">=", "≥"], ["=", "="]];
let TYPES: [string, string][];
localized(() => {
  TYPES = [["continuous", t("Continua")], ["integer", t("Entera")], ["binary", t("Binaria")]];
});

export async function importModel() {
  const path = await open({ title: t("Importar modelo"), multiple: false, filters: [{ name: t("Modelos lineales"), extensions: ["lp", "mps"] }] });
  if (typeof path !== "string") return;
  const model = await call<Json>("model_import", { path });
  replaceDraft(KIND, { ...emptyLinear(), ...model });
  choose(KIND);
  useStore.setState({ tab: "modelo" });
  toast({ tone: "ok", text: t("Modelo importado: {} variables y {} restricciones.", model.variables.length, model.constraints.length) });
}

export function openTemplate(id: string) {
  const t = useStore.getState().catalog.optimization_templates.find((t) => t.id === id);
  if (!t) return;
  replaceDraft(KIND, { ...emptyLinear(), ...structuredClone(t.params) });
  choose(KIND);
  useStore.setState({ tab: "modelo" });
}

/** Rows visible at once; larger imported models are edited in pieces. */
const SHOWN = 150;
const more = (n: number) => n > SHOWN && <p className="px-3 py-2 text-[11.5px] text-ink-3">{t("Se muestran {} de {}. El modelo completo se resuelve igualmente.", SHOWN, auto(n))}</p>;

const Card = ({ title, action, children }: { title: string; action?: React.ReactNode; children: React.ReactNode }) => (
  <section className="card mb-3 overflow-hidden">
    <header className="flex min-h-9 items-center justify-between border-b border-line px-3 py-1">
      <h3 className="font-semibold">{title}</h3>
      {action}
    </header>
    {children}
  </section>
);
const Head = ({ labels }: { labels: string[] }) => (
  <thead className="bg-subtle text-left text-[11.5px] text-ink-2">
    <tr>
      {labels.map((l, i) => (
        <th key={i} className="px-1.5 py-1 font-normal first:pl-3">
          {l}
        </th>
      ))}
    </tr>
  </thead>
);

/** The readable expression of a constraint imported as a list of terms. */
const readable = (c: Json) => (c.expression ? c.expression : Object.entries(c.terms ?? {}).map(([n, a]) => `${a}*${n}`).join(" + "));
const INCLUDES_RELATION = /[<>=]/;

export function LinearEditor() {
  const m = useLinear();
  const dataset = useStore(activeDataset);
  if (!m.variables.length && !m.table && !m.objective && !m.constraints.length)
    return (
      <Empty icon={ChartNoAxesCombined} title={t("Define qué quieres optimizar")}>
        <p className="mb-3">{t("Empieza con una plantilla de la cinta, importa un archivo .lp o .mps, o crea las variables de decisión.")}</p>
        <span className="flex justify-center gap-2">
          <Button variant="primary" icon={Plus} onClick={() => edit({ variables: [{ name: "x1", kind: "continuous", lower: null, upper: null, free: false, cost: 0 }] })}>{t("Primera variable")}</Button>
          <Button icon={FileInput} onClick={() => void attempt(importModel)}>{t("Importar .lp o .mps")}</Button>
          <Button disabled={!dataset} onClick={() => edit({ table: { name: columnsOf(dataset, "text")[0] ?? "", objective: columnsOf(dataset, "number")[0] ?? "", lower: null, upper: null, kind: "continuous", constraints: [] } })}>{t("Vincular dataset")}</Button>
        </span>
      </Empty>
    );
  const variable = (i: number, c: Json) => edit({ variables: m.variables.map((v: Json, k: number) => (k === i ? { ...v, ...c } : v)) });
  const constraint = (i: number, c: Json) => edit({ constraints: m.constraints.map((v: Json, k: number) => (k === i ? { ...v, ...c } : v)) });
  const costs = m.variables.some((v: Json) => v.cost);
  const next = (base: string, names: string[]) => {
    let i = names.length + 1;
    while (names.includes(`${base}${i}`)) i++;
    return `${base}${i}`;
  };
  return (
    <div className="p-3">
      <Card title={t("Objetivo")}>
        <div className="flex items-center gap-2 p-3">
          <Select label={t("Sentido")} className="!w-32 shrink-0" value={m.sense} options={[["maximize", t("Maximizar")], ["minimize", t("Minimizar")]]} onChange={(v) => edit({ sense: v })} />
          <TextInput label={t("Función objetivo")} mono live value={m.objective} placeholder={costs || m.table ? t("Se suma al coeficiente de cada variable") : "45*x1 + 30*x2"} onChange={(v) => edit({ objective: v })} />
        </div>
      </Card>
      <Card title={t("Variables de decisión ({})", auto(m.variables.length))} action={<Button variant="ghost" icon={Plus} onClick={() => edit({ variables: [...m.variables, { name: next("x", m.variables.map((v: Json) => v.name)), kind: "continuous", lower: null, upper: null, free: false, cost: 0 }] })}>{t("Variable")}</Button>}>
        <table className="w-full">
          <Head labels={[t("Nombre"), t("Tipo"), t("Mínimo"), t("Máximo"), t("Coef. objetivo"), "", ""]} />
          <tbody>
            {m.variables.slice(0, SHOWN).map((v: Json, i: number) => (
              <tr key={i} className="h-8 border-b border-line last:border-0">
                <td className="py-0.5 pl-3">
                  <TextInput label={t("Nombre de la variable")} mono value={v.name} onChange={(name) => variable(i, { name })} />
                </td>
                <td className="w-32 px-1.5">
                  <Select label={t("Tipo")} value={v.kind ?? "continuous"} options={TYPES} onChange={(kind) => variable(i, { kind })} />
                </td>
                <td className="w-28 px-1.5">{v.kind === "binary" ? <span className="text-ink-3">0</span> : <NumberInput label={t("Mínimo")} optional value={v.lower} placeholder={v.free ? "−∞" : "0"} onChange={(lower) => variable(i, { lower })} />}</td>
                <td className="w-28 px-1.5">{v.kind === "binary" ? <span className="text-ink-3">1</span> : <NumberInput label={t("Máximo")} optional value={v.upper} placeholder="∞" onChange={(upper) => variable(i, { upper })} />}</td>
                <td className="w-28 px-1.5">
                  <NumberInput label={t("Coeficiente en el objetivo")} value={v.cost ?? 0} onChange={(cost) => variable(i, { cost: cost ?? 0 })} />
                </td>
                <td className="w-24 px-1.5">
                  {v.kind !== "binary" && (
                    <Check checked={Boolean(v.free)} onChange={(free) => variable(i, { free })}>{t("Negativa")}</Check>
                  )}
                </td>
                <td className="w-8 pr-1">
                  <IconButton icon={Trash2} label={t("Quitar variable")} onClick={() => edit({ variables: m.variables.filter((_: Json, k: number) => k !== i) })} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        {more(m.variables.length)}
      </Card>
      <Card title={t("Restricciones ({})", auto(m.constraints.length))} action={<Button variant="ghost" icon={Plus} onClick={() => edit({ constraints: [...m.constraints, { name: `R${m.constraints.length + 1}`, expression: "", relation: "<=", rhs: 0 }] })}>{t("Restricción")}</Button>}>
        <table className="w-full">
          <Head labels={[t("Nombre"), t("Condición"), ""]} />
          <tbody>
            {m.constraints.slice(0, SHOWN).map((c: Json, i: number) => {
              const text = readable(c);
              return (
                <tr key={i} className="h-8 border-b border-line last:border-0">
                  <td className="w-52 py-0.5 pl-3">
                    <TextInput label={t("Nombre de la restricción")} live value={c.name ?? ""} placeholder={`R${i + 1}`} onChange={(name) => constraint(i, { name })} />
                  </td>
                  <td className="px-1.5">
                    <span className="flex items-center gap-1.5">
                      <TextInput label={t("Condición")} mono live value={text} placeholder="2*x1 + x2 <= 100" onChange={(expression) => constraint(i, { expression, terms: {} })} />
                      {!INCLUDES_RELATION.test(text) && (
                        <>
                          <Select label={t("Relación")} className="!w-14 shrink-0" value={c.relation ?? "<="} options={RELATIONS} onChange={(relation) => constraint(i, { relation })} />
                          <NumberInput label={t("Límite")} className="!w-28 shrink-0" value={c.rhs ?? 0} onChange={(rhs) => constraint(i, { rhs: rhs ?? 0 })} />
                        </>
                      )}
                    </span>
                  </td>
                  <td className="w-8 pr-1">
                    <IconButton icon={Trash2} label={t("Quitar restricción")} onClick={() => edit({ constraints: m.constraints.filter((_: Json, k: number) => k !== i) })} />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {more(m.constraints.length)}
      </Card>
      {(dataset || m.table) && <TableLink />}
    </div>
  );
}

function TableLink() {
  const m = useLinear();
  const dataset = useStore(activeDataset);
  const link = m.table as Json | null;
  const numbers = columnsOf(dataset, "number").map((c): [string, string] => [c, c]);
  const any = columnsOf(dataset, "any").map((c): [string, string] => [c, c]);
  const set = (c: Json) => edit({ table: { ...link, ...c } });
  return (
    <Card
      title={t("Variables vinculadas a una tabla")}
      action={
        <Check checked={Boolean(link)} disabled={!dataset} onChange={(on) => edit({ table: on ? { name: columnsOf(dataset, "text")[0] ?? any[0]?.[0] ?? "", objective: numbers[0]?.[0] ?? "", lower: null, upper: null, kind: "continuous", constraints: [] } : null })}>{t("Usar {}", dataset?.name ?? "dataset")}</Check>
      }
    >
      {!link ? (
        <p className="px-3 py-2.5 text-ink-2">{t("Crea una variable por cada fila del conjunto de datos activo y toma sus coeficientes de las columnas.")}</p>
      ) : !dataset ? (
        <p className="px-3 py-2.5 text-bad">{t("Este modelo toma sus variables de una tabla. Carga el conjunto de datos correspondiente.")}</p>
      ) : (
        <div className="p-3">
          <div className="grid grid-cols-[repeat(auto-fit,minmax(150px,1fr))] gap-2">
            <Labeled label={t("Nombre de la variable")}><Select value={link.name} options={any} onChange={(name) => set({ name })} /></Labeled>
            <Labeled label={t("Coeficiente en el objetivo")}><Select value={link.objective} options={numbers} onChange={(objective) => set({ objective })} /></Labeled>
            <Labeled label={t("Mínimo")}><Select value={link.lower ?? ""} options={[["", "0"], ...numbers]} onChange={(v) => set({ lower: v || null })} /></Labeled>
            <Labeled label={t("Máximo")}><Select value={link.upper ?? ""} options={[["", t("Sin límite")], ...numbers]} onChange={(v) => set({ upper: v || null })} /></Labeled>
            <Labeled label={t("Tipo")}><Select value={link.kind ?? "continuous"} options={TYPES} onChange={(kind) => set({ kind })} /></Labeled>
          </div>
          <div className="mt-3 flex items-center justify-between">
            <span className="text-ink-2">{t("Suma de cada columna por la cantidad elegida")}</span>
            <Button variant="ghost" icon={Plus} onClick={() => set({ constraints: [...(link.constraints ?? []), { column: numbers[0]?.[0] ?? "", relation: "<=", rhs: 0 }] })}>{t("Límite")}</Button>
          </div>
          {(link.constraints ?? []).map((c: Json, i: number) => {
            const change = (x: Json) => set({ constraints: link.constraints.map((o: Json, k: number) => (k === i ? { ...o, ...x } : o)) });
            return (
              <div key={i} className="mt-1.5 flex items-center gap-1.5">
                <Select label={t("Columna")} value={c.column} options={numbers} onChange={(column) => change({ column })} />
                <Select label={t("Relación")} className="!w-14 shrink-0" value={c.relation} options={RELATIONS} onChange={(relation) => change({ relation })} />
                <NumberInput label={t("Límite")} className="!w-32 shrink-0" value={c.rhs} onChange={(rhs) => change({ rhs: rhs ?? 0 })} />
                <IconButton icon={Trash2} label={t("Quitar límite")} onClick={() => set({ constraints: link.constraints.filter((_: Json, k: number) => k !== i) })} />
              </div>
            );
          })}
        </div>
      )}
    </Card>
  );
}

export function LinearInspector() {
  const m = useLinear();
  const record = useStore(currentRecord);
  const names = Object.keys(m.parameters);
  const parameters = (p: Json) => edit({ parameters: p });
  const sensitivity = record?.kind === KIND ? record.tables.find((t) => t.title.toLowerCase().includes("restric")) : undefined;
  return (
    <>
      <Panel
        title={t("Parámetros")}
        actions={
          <IconButton
            icon={Plus}
            label={t("Añadir parámetro")}
            onClick={() => {
              let i = names.length + 1;
              while (names.includes(`p${i}`)) i++;
              parameters({ ...m.parameters, [`p${i}`]: 0 });
            }}
          />
        }
      >
        {names.length === 0 && <p className="text-[11.5px] text-ink-3">{t("Valores con nombre que puedes usar en las expresiones y cambiar en cada escenario.")}</p>}
        <div className="space-y-1.5">
          {names.map((n, i) => (
            <div key={i} className="flex items-center gap-1.5">
              <TextInput label={t("Nombre del parámetro")} mono value={n} onChange={(v) => v.trim() && !names.includes(v.trim()) && parameters(Object.fromEntries(Object.entries(m.parameters).map(([k, x]) => [k === n ? v.trim() : k, x])))} />
              <NumberInput className="!w-24 shrink-0" label={t("Valor de {}", n)} value={m.parameters[n]} onChange={(v) => parameters({ ...m.parameters, [n]: v ?? 0 })} />
              <IconButton icon={Trash2} label={t("Quitar {}", n)} onClick={() => parameters(Object.fromEntries(Object.entries(m.parameters).filter(([k]) => k !== n)))} />
            </div>
          ))}
        </div>
      </Panel>
      <Panel title={t("Opciones del solver")}>
        <div className="space-y-3">
          <Labeled label={t("Límite de tiempo (s)")}>
            <NumberInput min={0.1} max={3600} value={m.time_limit} onChange={(v) => v && edit({ time_limit: v })} />
          </Labeled>
          <Labeled label={t("Gap MIP admitido")} help={t("0,01 detiene la búsqueda a un 1 % del óptimo.")}>
            <NumberInput min={0} max={1} value={m.mip_gap} onChange={(v) => edit({ mip_gap: v ?? 0 })} />
          </Labeled>
          <Check checked={m.relax} onChange={(relax) => edit({ relax })}>{t("Ignorar la integralidad")}</Check>
        </div>
      </Panel>
      {sensitivity && (
        <Panel title={t("Restricciones de la solución")}>
          <ul className="space-y-1.5">
            {sensitivity.rows.slice(0, 12).map((r, i) => (
              <li key={i} className="border-b border-line pb-1.5 last:border-0">
                <b className="block truncate font-semibold">{display(r[0])}</b>
                <dl className="grid grid-cols-2 gap-x-3 text-[11.5px]">
                  {sensitivity.columns.slice(1).map((c, k) => (
                    <div key={k} className="flex justify-between gap-1">
                      <dt className="truncate text-ink-3">{c.label}</dt>
                      <dd className="num">{display(r[k + 1], c.format)}</dd>
                    </div>
                  ))}
                </dl>
              </li>
            ))}
          </ul>
        </Panel>
      )}
    </>
  );
}

const KIND_S = "optim.scenarios";
export function ScenarioEditor() {
  const m = useLinear();
  const s = useStore((x) => x.drafts[KIND_S]) ?? { scenarios: [], simulation: null };
  const simulations = useStore((x) => x.results).filter((r) => r.kind === "risk.monte_carlo");
  const records = useStore((x) => x.records);
  const names = Object.keys(m.parameters);
  const set = (c: Json) => patch(KIND_S, c);
  if (!names.length)
    return (
      <Empty icon={ChartNoAxesCombined} title={t("Los escenarios cambian los parámetros del modelo")}>
        <p className="mb-3">{t("Usa valores con nombre en el objetivo o en las restricciones, por ejemplo «margen*x1», y define aquí cuánto valen en cada escenario.")}</p>
        <Button variant="primary" onClick={() => choose(KIND)}>{t("Ir al modelo")}</Button>
      </Empty>
    );
  const scaled = (k: number) => Object.fromEntries(names.map((n) => [n, Number((m.parameters[n] * k).toPrecision(8))]));
  const scenarios = s.scenarios as { name: string; values: Record<string, number> }[];
  const link = s.simulation as { result_id: string; links: { parameter: string; variable: string; inverse: boolean }[] } | null;
  const variables = link ? Object.keys(records[link.result_id]?.payload?.percentiles ?? {}) : [];
  const useSimulation = async (id: string) => {
    if (!id) return set({ simulation: null });
    const r = records[id] ?? (await attempt(() => call<(typeof records)[string]>("result", { id })));
    if (!r) return;
    useStore.setState((x) => ({ records: { ...x.records, [id]: r } }));
    const available = Object.keys(r.payload.percentiles);
    const match = names.filter((n) => available.includes(n));
    set({ simulation: { result_id: id, links: match.length ? match.map((n) => ({ parameter: n, variable: n, inverse: false })) : [{ parameter: names[0], variable: available[0], inverse: false }] } });
  };
  return (
    <div className="p-3">
      <Card
        title={t("Escenarios")}
        action={
          <span className="flex gap-1">
            <Button variant="ghost" onClick={() => set({ scenarios: [{ name: t("Pesimista"), values: scaled(0.9) }, { name: "Base", values: { ...m.parameters } }, { name: t("Optimista"), values: scaled(1.1) }] })}>{t("Pesimista, base y optimista")}</Button>
            <Button variant="ghost" icon={Plus} onClick={() => set({ scenarios: [...scenarios, { name: t("Escenario {}", scenarios.length + 1), values: { ...m.parameters } }] })}>{t("Escenario")}</Button>
          </span>
        }
      >
        {scenarios.length === 0 ? (
          <p className="px-3 py-3 text-ink-2">{t("Crea escenarios a mano o tómalos de los percentiles de una simulación. Los valores iniciales de pesimista y optimista varían un 10 % y puedes editarlos.")}</p>
        ) : (
          <div className="overflow-x-auto">
            <table>
              <thead className="bg-subtle">
                <tr>
                  <th className="min-w-44 px-3 text-left text-[11.5px] font-normal text-ink-2">{t("Parámetro")}</th>
                  {scenarios.map((x, i) => (
                    <th key={i} className="min-w-36 p-1">
                      <span className="flex">
                        <TextInput label={t("Nombre del escenario")} live value={x.name} onChange={(name) => set({ scenarios: scenarios.map((o, k) => (k === i ? { ...o, name } : o)) })} />
                        <IconButton icon={Trash2} label={t("Quitar escenario")} onClick={() => set({ scenarios: scenarios.filter((_, k) => k !== i) })} />
                      </span>
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {names.map((n) => (
                  <tr key={n} className="border-t border-line">
                    <th className="num px-3 text-left font-normal">{n}</th>
                    {scenarios.map((x, i) => (
                      <td key={i} className="p-1">
                        <NumberInput label={t("{} en {}", n, x.name)} value={x.values[n] ?? m.parameters[n]} onChange={(v) => set({ scenarios: scenarios.map((o, k) => (k === i ? { ...o, values: { ...o.values, [n]: v ?? 0 } } : o)) })} />
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
      <Card title={t("Percentiles de una simulación de Monte Carlo")}>
        <div className="p-3">
          <Labeled label={t("Simulación")} help={simulations.length ? t("Añade los escenarios P10, P50 y P90 de las variables vinculadas.") : t("Ejecuta antes un modelo en el módulo Riesgo.")}>
            <Select value={link?.result_id ?? ""} disabled={!simulations.length} options={[["", t("Ninguna")], ...simulations.map((r): [string, string] => [r.id, `${r.title} · ${new Date(r.created_at).toLocaleTimeString(locale())}`])]} onChange={(v) => void useSimulation(v)} />
          </Labeled>
          {link && (
            <div className="mt-3 space-y-1.5">
              {link.links.map((l, i) => {
                const change = (c: Json) => set({ simulation: { ...link, links: link.links.map((o, k) => (k === i ? { ...o, ...c } : o)) } });
                return (
                  <div key={i} className="flex items-center gap-2">
                    <Select label={t("Parámetro")} value={l.parameter} options={names.map((n) => [n, n])} onChange={(parameter) => change({ parameter })} />
                    <span className="text-ink-3">{t("toma")}</span>
                    <Select label={t("Variable simulada")} value={l.variable} options={variables.map((n) => [n, n])} onChange={(variable) => change({ variable })} />
                    <span className="w-40 shrink-0">
                      <Check checked={l.inverse} onChange={(inverse) => change({ inverse })}>{t("Invertir percentiles")}</Check>
                    </span>
                    <IconButton icon={Trash2} label={t("Quitar vínculo")} onClick={() => set({ simulation: { ...link, links: link.links.filter((_, k) => k !== i) } })} />
                  </div>
                );
              })}
              <Button variant="ghost" icon={Plus} onClick={() => set({ simulation: { ...link, links: [...link.links, { parameter: names[0], variable: variables[0], inverse: false }] } })}>{t("Vincular otro parámetro")}</Button>
            </div>
          )}
        </div>
      </Card>
    </div>
  );
}
