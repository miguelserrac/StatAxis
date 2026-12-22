import { Dices, Plus, Trash2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { localized, t } from "../lib/i18n";
import { Mini } from "../components/Charts";
import { Button, Check, cx, Empty, IconButton, Labeled, NumberInput, Panel, Select, Slider, TextInput } from "../components/ui";
import { asError, call } from "../lib/api";
import { auto, editable, num, parseNumber } from "../lib/format";
import { columnsOf } from "../lib/methods";
import { activeDataset, attempt, emptyRisk, patch, replaceDraft, useStore } from "../lib/store";
import type { Curve, Distribution, RiskModel } from "../lib/types";

const KIND = "risk.monte_carlo";
let FAMILIES: Record<string, { label: string; start: Distribution; params: [string, string][] }>;
localized(() => {
  FAMILIES = {
    normal: { label: t("Normal"), start: { family: "normal", mean: 100, std: 10 }, params: [["mean", t("Media")], ["std", t("Desviación típica")]] },
    lognormal: { label: "Lognormal", start: { family: "lognormal", mu: 0, sigma: 0.25 }, params: [["mu", t("μ (media del log)")], ["sigma", t("σ (desv. del log)")]] },
    triangular: { label: "Triangular", start: { family: "triangular", min: 80, mode: 100, max: 130 }, params: [["min", t("Mínimo")], ["mode", t("Más probable")], ["max", t("Máximo")]] },
    pert: { label: "PERT", start: { family: "pert", min: 80, mode: 100, max: 130 }, params: [["min", t("Mínimo")], ["mode", t("Más probable")], ["max", t("Máximo")]] },
    uniform: { label: t("Uniforme"), start: { family: "uniform", min: 80, max: 120 }, params: [["min", t("Mínimo")], ["max", t("Máximo")]] },
    beta: { label: "Beta", start: { family: "beta", alpha: 2, beta: 5, min: 0, max: 1 }, params: [["alpha", "α"], ["beta", "β"], ["min", t("Mínimo")], ["max", t("Máximo")]] },
    discrete: { label: t("Discreta"), start: { family: "discrete", values: [0, 1], probabilities: [0.5, 0.5] }, params: [] },
    poisson: { label: "Poisson", start: { family: "poisson", lambda: 4 }, params: [["lambda", t("λ (media)")]] },
    gamma: { label: "Gamma", start: { family: "gamma", shape: 2, scale: 1 }, params: [["shape", t("Forma")], ["scale", t("Escala")]] },
    weibull: { label: "Weibull", start: { family: "weibull", shape: 1.5, scale: 1 }, params: [["shape", t("Forma")], ["scale", t("Escala")]] },
    exponential: { label: t("Exponencial"), start: { family: "exponential", rate: 1 }, params: [["rate", t("Tasa")]] },
  };
});

export function describe(d: Distribution): string {
  if (d.family === "discrete") return t("{} valores", d.values.length);
  return (FAMILIES[d.family]?.params ?? []).map(([k]) => auto(d[k])).join(" · ");
}

function useCurve(d: Distribution | undefined): { curve: Curve | null; error: string | null } {
  const [state, setState] = useState<{ curve: Curve | null; error: string | null }>({ curve: null, error: null });
  const key = JSON.stringify(d);
  useEffect(() => {
    if (!d) return;
    let live = true;
    call<Curve>("input_curve", { distribution: d }).then((curve) => live && setState({ curve, error: null }), (e) => live && setState({ curve: null, error: asError(e).message }));
    return () => {
      live = false;
    };
  }, [key]);
  return state;
}

export const useRisk = () => {
  const m = (useStore((s) => s.drafts[KIND]) ?? null) as RiskModel | null;
  return m ?? emptyRisk();
};
const edit = (c: Partial<RiskModel>) => patch(KIND, c);

function free(base: string, taken: string[]): string {
  let i = 1;
  while (taken.includes(`${base}_${i}`)) i++;
  return `${base}_${i}`;
}

function InputRow({ model, i }: { model: RiskModel; i: number }) {
  const selected = useStore((s) => s.input === i);
  const input = model.inputs[i];
  const { curve, error } = useCurve(input.distribution);
  const rename = (name: string) => {
    const old = input.name;
    edit({
      inputs: model.inputs.map((x, k) => (k === i ? { ...x, name } : x)),
      correlations: model.correlations && { ...model.correlations, names: model.correlations.names.map((n) => (n === old ? name : n)) },
    });
  };
  const select = () => useStore.setState({ input: i, inspector: true });
  return (
    <tr className={cx("h-9 border-b border-line last:border-0", selected && "bg-accent-soft")} onFocus={select} onClick={select}>
      <td className="w-[34%] py-1 pl-3 pr-2">
        <TextInput label={t("Nombre de la entrada")} mono value={input.name} onChange={rename} />
      </td>
      <td className="whitespace-nowrap pr-2">{FAMILIES[input.distribution.family]?.label}</td>
      <td className="num max-w-44 truncate pr-2 text-ink-2">{describe(input.distribution)}</td>
      <td className="w-28 pr-2">{curve ? <Mini kind="area" values={curve.y} x={curve.x} discrete={curve.discrete} height={24} /> : <span className="text-[11px] text-bad">{error ? t("Revisa") : ""}</span>}</td>
      <td className="w-8 pr-2">
        <IconButton
          icon={Trash2}
          label={t("Quitar entrada")}
          onClick={(e) => {
            e.stopPropagation();
            useStore.setState({ input: null });
            const k = model.correlations?.names.indexOf(input.name) ?? -1;
            const c = model.correlations;
            edit({
              inputs: model.inputs.filter((_, x) => x !== i),
              correlations: c && k >= 0 ? (c.names.length > 2 ? { names: c.names.filter((_, x) => x !== k), matrix: c.matrix.filter((_, x) => x !== k).map((r) => r.filter((_, x) => x !== k)) } : null) : c,
            });
          }}
        />
      </td>
    </tr>
  );
}

function CorrelationEditor({ model }: { model: RiskModel }) {
  const c = model.correlations;
  const names = c?.names ?? [];
  const change = (chosen: string[]) => {
    if (chosen.length < 1) return edit({ correlations: null });
    const at = (a: string, b: string) => (a === b ? 1 : names.includes(a) && names.includes(b) ? c!.matrix[names.indexOf(a)][names.indexOf(b)] : 0);
    edit({ correlations: { names: chosen, matrix: chosen.map((a) => chosen.map((b) => at(a, b))) } });
  };
  const set = (i: number, j: number, v: number) => edit({ correlations: { names, matrix: c!.matrix.map((r, a) => r.map((x, b) => ((a === i && b === j) || (a === j && b === i) ? v : x))) } });
  return (
    <div className="p-3">
      <div className="flex flex-wrap gap-x-4 gap-y-1.5">
        {model.inputs.map((i) => (
          <Check key={i.name} checked={names.includes(i.name)} onChange={(on) => change(model.inputs.map((x) => x.name).filter((n) => (n === i.name ? on : names.includes(n))))}>
            {i.name}
          </Check>
        ))}
      </div>
      {names.length > 1 && (
        <div className="mt-3 overflow-x-auto">
          <table className="border-collapse">
            <thead>
              <tr>
                <td />
                {names.slice(0, -1).map((n) => (
                  <th key={n} className="max-w-24 truncate px-1 pb-1 text-left text-[11px] font-normal text-ink-3">
                    {n}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {names.slice(1).map((n, r) => (
                <tr key={n}>
                  <th className="max-w-44 truncate pr-2 text-right text-[11.5px] font-normal">{n}</th>
                  {names.slice(0, r + 1).map((m, k) => (
                    <td key={m} className="w-20 p-0.5">
                      <NumberInput label={t("Correlación entre {} y {}", n, m)} min={-1} max={1} value={c!.matrix[r + 1][k]} onChange={(v) => set(r + 1, k, v ?? 0)} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <p className="mt-2 text-[11.5px] text-ink-3">{t("Correlaciones de rangos impuestas con el método de Iman-Conover; cada entrada conserva su distribución.")}</p>
    </div>
  );
}

const Card = ({ title, hint, action, children }: { title: string; hint?: string; action?: React.ReactNode; children: React.ReactNode }) => (
  <section className="card mb-3 min-w-0 overflow-hidden">
    <header className="flex min-h-9 items-center gap-3 border-b border-line px-3 py-1">
      <h3 className="shrink-0 font-semibold">{title}</h3>
      {hint && <span className="truncate text-[11.5px] text-ink-3">{hint}</span>}
      <span className="ml-auto">{action}</span>
    </header>
    {children}
  </section>
);

export function RiskEditor() {
  const model = useRisk();
  const template = useStore((s) => s.catalog.risk_template);
  const functions = useStore((s) => s.catalog.functions);
  const taken = [...model.inputs.map((i) => i.name), ...model.equations.map((e) => e.name)];
  const addInput = () => {
    edit({ inputs: [...model.inputs, { name: free("entrada", taken), distribution: { ...FAMILIES.pert.start } }] });
    useStore.setState({ input: model.inputs.length, inspector: true });
  };
  if (!model.inputs.length && !model.equations.length)
    return (
      <Empty icon={Dices} title={t("Construye un modelo de riesgo")}>
        <p className="mb-3">{t("Define entradas con incertidumbre, escribe las ecuaciones que las combinan y elige los indicadores que quieres medir.")}</p>
        <span className="flex justify-center gap-2">
          <Button variant="primary" onClick={() => replaceDraft(KIND, structuredClone(template))}>{t("Abrir plantilla de proyecto industrial")}</Button>
          <Button icon={Plus} onClick={addInput}>{t("Empezar en blanco")}</Button>
        </span>
      </Empty>
    );
  const equation = (i: number, c: object) => edit({ equations: model.equations.map((e, k) => (k === i ? { ...e, ...c } : e)) });
  const renameEquation = (i: number, name: string) => {
    const old = model.equations[i].name;
    edit({ equations: model.equations.map((e, k) => (k === i ? { ...e, name } : e)), outputs: model.outputs.map((o) => (o.name === old ? { ...o, name } : o)) });
  };
  const output = (i: number, c: object) => edit({ outputs: model.outputs.map((o, k) => (k === i ? { ...o, ...c } : o)) });
  const measured = model.outputs.map((o) => o.name);
  return (
    <div className="p-3">
      <Card title={t("1. Entradas inciertas")} hint={t("Selecciona una para editar su distribución en el inspector")} action={<Button variant="ghost" icon={Plus} onClick={addInput}>{t("Entrada")}</Button>}>
        <table className="w-full text-left">
          <tbody>
            {model.inputs.map((_, i) => (
              <InputRow key={i} model={model} i={i} />
            ))}
          </tbody>
        </table>
        {model.inputs.length > 1 && (
          <details className="border-t border-line">
            <summary className="px-3 py-1.5 text-ink-2 hover:text-ink">{t("Correlaciones entre entradas{}", model.correlations ? ` (${model.correlations.names.length})` : "")}</summary>
            <CorrelationEditor model={model} />
          </details>
        )}
      </Card>
      <Card title={t("2. Ecuaciones")} hint={t("En cualquier orden; el motor resuelve las dependencias")} action={<Button variant="ghost" icon={Plus} onClick={() => edit({ equations: [...model.equations, { name: free("calculo", taken), expression: "" }] })}>{t("Ecuación")}</Button>}>
        <table className="w-full">
          <tbody>
            {model.equations.map((e, i) => (
              <tr key={i} className="h-8 border-b border-line last:border-0">
                <td className="w-52 py-0.5 pl-3">
                  <TextInput label={t("Nombre de la ecuación")} mono value={e.name} onChange={(name) => renameEquation(i, name)} />
                </td>
                <td className="w-6 text-center text-ink-3">=</td>
                <td className="py-0.5">
                  <TextInput label={t("Expresión de {}", e.name)} mono live value={e.expression} aria-invalid={!e.expression.trim()} onChange={(expression) => equation(i, { expression })} />
                </td>
                <td className="w-8 px-1">
                  <IconButton icon={Trash2} label={t("Quitar ecuación")} onClick={() => edit({ equations: model.equations.filter((_, k) => k !== i), outputs: model.outputs.filter((o) => o.name !== e.name) })} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <details className="border-t border-line">
          <summary className="px-3 py-1.5 text-ink-2 hover:text-ink">{t("Funciones disponibles")}</summary>
          <p className="num selectable flex flex-wrap gap-x-4 gap-y-1 px-3 pb-3 text-[11.5px] text-ink-2">
            {functions.map((f) => (
              <span key={f}>{f}</span>
            ))}
          </p>
        </details>
      </Card>
      <Card
        title={t("3. Indicadores")}
        hint={t("Resultados que se registran en cada iteración")}
        action={
          <Select
            label={t("Añadir indicador")}
            className="!w-44"
            value=""
            options={[["", t("Añadir indicador…")], ...model.equations.filter((e) => !measured.includes(e.name)).map((e): [string, string] => [e.name, e.name])]}
            onChange={(name) => name && edit({ outputs: [...model.outputs, { name, label: null, threshold: 0, goal: "higher" }] })}
          />
        }
      >
        {model.outputs.length === 0 ? (
          <p className="px-3 py-3 text-ink-2">{t("Elige al menos una ecuación, por ejemplo el VAN o la TIR.")}</p>
        ) : (
          <table className="w-full text-left">
            <thead className="bg-subtle text-[11.5px] text-ink-2">
              <tr>
                <th className="px-3 py-1 font-normal">{t("Ecuación")}</th>
                <th className="font-normal">{t("Etiqueta")}</th>
                <th className="font-normal">{t("Umbral")}</th>
                <th className="font-normal">{t("Objetivo")}</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {model.outputs.map((o, i) => (
                <tr key={o.name} className="h-8 border-b border-line last:border-0">
                  <td className="num px-3">{o.name}</td>
                  <td className="pr-2">
                    <TextInput label={t("Etiqueta")} live value={o.label ?? ""} placeholder={o.name} onChange={(v) => output(i, { label: v || null })} />
                  </td>
                  <td className="w-32 pr-2">
                    <NumberInput label={t("Umbral")} optional value={o.threshold} onChange={(v) => output(i, { threshold: v })} />
                  </td>
                  <td className="w-40 pr-1">
                    <Select label={t("Objetivo")} value={o.goal} options={[["higher", t("Mayor es mejor")], ["lower", t("Menor es mejor")]]} onChange={(v) => output(i, { goal: v })} />
                  </td>
                  <td className="w-8 pr-1">
                    <IconButton icon={Trash2} label={t("Quitar indicador")} onClick={() => edit({ outputs: model.outputs.filter((_, k) => k !== i) })} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Card>
    </div>
  );
}

const SIZES = [1000, 5000, 10000, 25000, 50000, 100000, 250000];

function DiscreteEditor({ d, onChange }: { d: Distribution; onChange: (d: Distribution) => void }) {
  const text = useMemo<string>(() => d.values.map((v: number, i: number) => `${editable(v)} : ${editable(d.probabilities[i])}`).join("\n"), [d]);
  const [draft, setDraft] = useState(text);
  useEffect(() => setDraft(text), [text]);
  return (
    <Labeled label={t("Valor : probabilidad (uno por línea)")}>
      <textarea
        rows={5}
        className="field num"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => {
          const rows = draft.split("\n").map((l) => l.split(/[:;]/).map(parseNumber)).filter((r) => r.length === 2 && r[0] !== null && r[1] !== null) as number[][];
          if (rows.length) onChange({ family: "discrete", values: rows.map((r) => r[0]), probabilities: rows.map((r) => r[1]) });
          else setDraft(text);
        }}
      />
    </Labeled>
  );
}

function FitPicker({ onPick }: { onPick: (d: Distribution) => void }) {
  const dataset = useStore(activeDataset);
  const names = columnsOf(dataset, "number");
  const [column, setColumn] = useState("");
  const [fits, setFits] = useState<{ label: string; description: string; aic: number; distribution: Distribution; curve: Curve }[] | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    setColumn(names[0] ?? "");
    setFits(null);
  }, [dataset?.id]);
  if (!dataset) return <p className="text-[11.5px] text-ink-3">{t("Carga un conjunto de datos para ajustar esta entrada a valores históricos.")}</p>;
  const fit = async () => {
    setBusy(true);
    const r = await attempt(() => call<NonNullable<typeof fits>>("fit_input", { id: dataset.id, column }));
    setBusy(false);
    if (r) setFits(r);
  };
  return (
    <>
      <Select label={t("Columna")} value={column} options={names.map((c) => [c, c])} onChange={(v) => { setColumn(v); setFits(null); }} />
      <Button className="mt-2 w-full" disabled={!column || busy} onClick={() => void fit()}>
        {busy ? t("Ajustando…") : t("Ajustar desde dataset")}
      </Button>
      {fits && (
        <ul className="mt-2 divide-y divide-line rounded-sm border border-line">
          {fits.slice(0, 5).map((f) => (
            <li key={f.label}>
              <button type="button" className="w-full px-2 py-1.5 text-left hover:bg-hover" onClick={() => onPick(f.distribution)}>
                <span className="flex justify-between">
                  <b className="font-semibold">{f.label}</b>
                  <span className="num text-[11px] text-ink-3">{"AIC "}{num(f.aic, 1)}</span>
                </span>
                <Mini kind="area" values={f.curve.y} x={f.curve.x} height={22} />
              </button>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

export function RiskInspector() {
  const model = useRisk();
  const index = useStore((s) => s.input);
  const input = index === null ? undefined : model.inputs[index];
  const { curve, error } = useCurve(input?.distribution);
  const set = (d: Distribution) => edit({ inputs: model.inputs.map((x, k) => (k === index ? { ...x, distribution: d } : x)) });
  const d = input?.distribution;
  return (
    <>
      <Panel title={t("Simulación")}>
        <div className="space-y-3">
          <div>
            <span className="mb-1 block text-[11.5px] text-ink-2">{t("Iteraciones")}</span>
            <div className="flex items-center gap-2">
              <Slider label={t("Iteraciones")} min={0} max={SIZES.length - 1} step={1} value={Math.max(0, SIZES.findLastIndex((s) => s <= model.iterations))} onChange={(i) => edit({ iterations: SIZES[i] })} />
              <NumberInput className="!w-20 shrink-0" label={t("Iteraciones")} integer min={1000} max={250000} value={model.iterations} onChange={(v) => v && edit({ iterations: v })} />
            </div>
          </div>
          <Labeled label={t("Muestreo")}>
            <Select value={model.sampling} options={[["latin_hypercube", t("Hipercubo latino (LHS)")], ["monte_carlo", t("Monte Carlo simple")]]} onChange={(v) => edit({ sampling: v as RiskModel["sampling"] })} />
          </Labeled>
        </div>
      </Panel>
      {input && d ? (
        <>
          <Panel title={t("Distribución de {}", input.name)}>
            <div className="space-y-3">
              <div className="rounded-sm border border-line bg-subtle p-2">
                {curve ? (
                  <>
                    <Mini kind="area" values={curve.y} x={curve.x} discrete={curve.discrete} height={72} />
                    <p className="num mt-1 flex justify-between text-[11px] text-ink-2">
                      <span>P5 {auto(curve.p5)}</span>
                      <span>x̄ {auto(curve.mean)}</span>
                      <span>P95 {auto(curve.p95)}</span>
                    </p>
                  </>
                ) : (
                  <p className="text-[11.5px] text-bad">{error}</p>
                )}
              </div>
              <Labeled label={t("Familia")}>
                <Select value={d.family} options={Object.entries(FAMILIES).map(([k, f]) => [k, f.label])} onChange={(v) => set(structuredClone(FAMILIES[v].start))} />
              </Labeled>
              {d.family === "discrete" ? (
                <DiscreteEditor d={d} onChange={set} />
              ) : (
                <div className="grid grid-cols-2 gap-2">
                  {FAMILIES[d.family]?.params.map(([k, label]) => (
                    <Labeled key={k} label={label}>
                      <NumberInput value={d[k]} onChange={(v) => set({ ...d, [k]: v ?? 0 })} />
                    </Labeled>
                  ))}
                </div>
              )}
            </div>
          </Panel>
          <Panel title={t("Ajuste a datos")}>
            <FitPicker onPick={set} />
          </Panel>
        </>
      ) : (
        <p className="p-3 text-ink-2">{t("Selecciona una entrada incierta para editar su distribución.")}</p>
      )}
    </>
  );
}
