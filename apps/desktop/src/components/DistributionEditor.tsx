import { DISTRIBUTIONS, firstOf, type DistributionValue } from "../lib/distributions";
import { t } from "../lib/i18n";
import { Labeled, NumberInput, Select } from "./ui";

/** Family and parameters of a continuous distribution. */
export function DistributionEditor({ value, onChange }: { value: DistributionValue; onChange: (v: DistributionValue) => void }) {
  const info = DISTRIBUTIONS.find((d) => d.id === value.family) ?? DISTRIBUTIONS[0];
  return (
    <div className="space-y-2">
      <Select label={t("Distribución")} value={value.family} options={DISTRIBUTIONS.map((d) => [d.id, d.label])} onChange={(f) => onChange(firstOf(f))} />
      <div className="grid grid-cols-2 gap-2">
        {info.params.map(([k, label]) => (
          <Labeled key={`${info.id}/${k}`} label={label}>
            <NumberInput value={value[k] as number} onChange={(v) => v !== null && onChange({ ...value, [k]: v })} />
          </Labeled>
        ))}
      </div>
    </div>
  );
}
