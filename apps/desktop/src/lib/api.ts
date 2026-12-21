import { invoke } from "@tauri-apps/api/core";
import type { EngineError } from "./types";

/** Runs an engine command on a worker thread. */
export function call<T>(command: string, args: object = {}): Promise<T> {
  return invoke<T>("engine", { command, args });
}

export function asError(e: unknown): EngineError {
  if (e && typeof e === "object" && "message" in e) {
    const o = e as Partial<EngineError>;
    return { code: o.code ?? "internal", message: String(o.message), hint: o.hint ?? null };
  }
  return { code: "internal", message: String(e), hint: null };
}
