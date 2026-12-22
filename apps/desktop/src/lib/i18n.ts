import { en } from "../locales/en.ts";

// The Spanish text is the key of every message, so a text without its English
// version does not compile. `{}` marks the place of each argument.
export type Lang = "es" | "en";
export type Message = keyof typeof en;
type Args<S extends string> = S extends `${string}{}${infer Rest}` ? [string | number, ...Args<Rest>] : [];

let current: Lang = "es";
const builders: (() => void)[] = [];

export const language = () => current;
/** Locale for dates and for ordering texts. */
export const locale = () => (current === "es" ? "es-ES" : "en-GB");

export function t<K extends Message>(message: K, ...args: Args<K>): string {
  const text: string = current === "es" ? message : en[message];
  if (!args.length) return text;
  let i = 0;
  return text.replace(/\{\}/g, () => String(args[i++]));
}

/** Runs now and after each change of language; for constants that hold texts. */
export function localized(build: () => void) {
  builders.push(build);
  build();
}

export function setLanguage(lang: Lang) {
  if (lang === current) return;
  current = lang;
  if (typeof document !== "undefined") document.documentElement.lang = lang;
  builders.forEach((f) => f());
}
