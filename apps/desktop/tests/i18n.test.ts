import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { auto, axis, display, parseNumber } from "../src/lib/format.ts";
import { localized, setLanguage, t } from "../src/lib/i18n.ts";
import { en } from "../src/locales/en.ts";

const root = join(import.meta.dirname, "../src");
const files = readdirSync(root, { recursive: true, encoding: "utf8" })
  .filter((f) => /\.tsx?$/.test(f) && !f.includes("locales") && !f.endsWith("i18n.ts"))
  .map((f) => [f, readFileSync(join(root, f), "utf8")] as const);
/** Names of the days that the chart library takes as they are in Spanish. */
const WEEKDAYS = /^"(miércoles|sábado|mié|sáb)"$/;
const messages: Record<string, string> = en;

test("every text of the interface has its English version", () => {
  const used = new Set<string>();
  const missing: string[] = [];
  for (const [file, source] of files)
    for (const m of source.matchAll(/(?<![\w.])(?:t|msg)\(\s*("(?:[^"\\]|\\.)*")/g)) {
      const key = JSON.parse(m[1]) as string;
      used.add(key);
      if (!(key in messages)) missing.push(`${file}: ${key}`);
    }
  assert.deepEqual(missing, []);
  assert.deepEqual(Object.keys(messages).filter((k) => !used.has(k)), [], "texts that are no longer used");
  assert.ok(used.size > 400);
});

test("translations keep the arguments and are not empty", () => {
  const count = (s: string) => s.split("{}").length;
  assert.deepEqual(Object.entries(messages).filter(([k, v]) => count(k) !== count(v) || !v.trim()), []);
});

test("no text is written outside the dictionary", () => {
  const loose: string[] = [];
  for (const [file, source] of files) {
    const code = source.replace(/\/\*[\s\S]*?\*\/|(?<!:)\/\/.*$/gm, "").replace(/(?<![\w.])(?:t|msg)\(\s*"(?:[^"\\]|\\.)*"/g, "");
    // Accented Spanish between quotes or tags; the name of the language is not translated.
    for (const m of code.matchAll(/"[^"\n]*[áéíóúñ¿¡Á-Ú][^"\n]*"|>[^<>{}\n]*[áéíóúñ¿¡][^<>{}\n]*</g)) if (m[0] !== '"Español"' && !WEEKDAYS.test(m[0])) loose.push(`${file}: ${m[0]}`);
  }
  assert.deepEqual(loose, []);
});

test("texts and numbers change with the language and come back", () => {
  let label = "";
  localized(() => {
    label = t("Número");
  });
  assert.equal(label, "Número");
  setLanguage("en");
  assert.equal(label, "Number");
  assert.equal(t("Tipo: {}", "x"), "Type: x");
  assert.equal(auto(1234567.5), "1,234,567.5");
  assert.equal(display(0.0004, "p_value"), "< 0.001");
  assert.equal(axis(120000), "120k");
  assert.equal(parseNumber("1,234"), 1234);
  assert.equal(parseNumber("1,234.5"), 1234.5);
  setLanguage("es");
  assert.equal(label, "Número");
  assert.equal(parseNumber("1,234"), 1.234);
});
