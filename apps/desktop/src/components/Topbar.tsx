import { Check as Tick, Copy, Minus, Moon, Search, Settings2, Square, Sun, X } from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useState } from "react";
import { megabytes } from "../lib/format";
import { MODULES } from "../lib/methods";
import { applySettings, attempt, goTo, releaseMemory, toast, updateProject, useStore } from "../lib/store";
import { Button, Check, cx, IconButton, Popover, TextInput } from "./ui";

function CopyButton({ label, text }: { label: string; text: string }) {
  const [done, setDone] = useState(false);
  return (
    <Button
      className="flex-1"
      icon={done ? Tick : Copy}
      onClick={() =>
        void navigator.clipboard.writeText(text).then(
          () => {
            setDone(true);
            setTimeout(() => setDone(false), 1500);
          },
          () => toast({ tone: "error", text: "No se pudo copiar. Selecciona el texto y cópialo a mano." }),
        )
      }
    >
      {done ? "Copiado" : label}
    </Button>
  );
}

function McpPill() {
  const [open, setOpen] = useState(false);
  const { mcp, settings } = useStore();
  const http = { mcpServers: { stataxis: { type: "http", url: `http://127.0.0.1:${mcp.port}/mcp`, ...(settings.mcp_token ? { headers: { Authorization: `Bearer ${settings.mcp_token}` } } : {}) } } };
  const args = settings.mcp_port === 47831 ? [] : ["--port", String(settings.mcp_port)];
  const stdio = { mcpServers: { stataxis: { command: mcp.bridge, args, ...(settings.mcp_token ? { env: { STATAXIS_MCP_TOKEN: settings.mcp_token } } : {}) } } };
  const toggle = (c: Partial<typeof settings>) => void attempt(() => applySettings({ ...settings, ...c }));
  return (
    <div className="relative">
      <button type="button" aria-expanded={open} className="num flex h-6 items-center whitespace-nowrap gap-1.5 rounded-sm border border-line px-2 text-[11.5px] hover:bg-hover" onClick={() => setOpen(!open)}>
        <span className={cx("h-1.5 w-1.5 rounded-full", mcp.running ? "bg-ok" : settings.mcp_enabled ? "bg-bad" : "bg-ink-3")} />
        MCP :{mcp.port}
        <span className="sr-only">{mcp.running ? "activo" : "detenido"}</span>
      </button>
      <Popover open={open} onClose={() => setOpen(false)} width={360}>
        <div className="space-y-3 p-3">
          <div className="flex items-center justify-between">
            <h3 className="font-semibold">Servidor MCP local</h3>
            <span className={mcp.running ? "text-ok" : "text-ink-3"}>{mcp.running ? "Activo" : "Detenido"}</span>
          </div>
          {mcp.error && <p className="rounded-sm bg-bad-soft px-2 py-1.5 text-bad">{mcp.error}</p>}
          <p className="text-ink-2">Permite que clientes MCP externos carguen datos y ejecuten análisis en esta ventana. Solo acepta conexiones de este equipo.</p>
          <Check checked={settings.mcp_enabled} onChange={(mcp_enabled) => toggle({ mcp_enabled })}>
            Servidor activado
          </Check>
          <Check checked={settings.auto_focus} onChange={(auto_focus) => toggle({ auto_focus })}>
            Auto-enfocar en vivo cada resultado
          </Check>
          <div>
            <p className="mb-1 text-[11.5px] text-ink-2">Configuración para el cliente (mcpServers)</p>
            <pre className="num selectable max-h-32 overflow-auto rounded-sm border border-line bg-subtle p-2 text-[11px] leading-snug">{JSON.stringify(http, null, 2)}</pre>
            <div className="mt-2 flex gap-2">
              <CopyButton label="Copiar HTTP" text={JSON.stringify(http, null, 2)} />
              <CopyButton label="Copiar stdio" text={JSON.stringify(stdio, null, 2)} />
            </div>
          </div>
          <Button variant="ghost" className="w-full" onClick={() => { setOpen(false); useStore.setState({ dialog: "settings" }); }}>
            Puerto, token y carpetas permitidas
          </Button>
        </div>
      </Popover>
    </div>
  );
}

export function Topbar() {
  const module = useStore((s) => s.module);
  const { name } = useStore((s) => s.project);
  const dirty = useStore((s) => s.dirty);
  const memory = useStore((s) => s.memory);
  const settings = useStore((s) => s.settings);
  const dark = settings.theme === "dark";
  const window = getCurrentWindow();
  return (
    <header data-tauri-drag-region className="mica relative z-20 flex h-10 shrink-0 items-center gap-3 border-b border-line pl-3 max-[1180px]:gap-2">
      <span data-tauri-drag-region className="flex shrink-0 items-center gap-2">
        <span aria-hidden className="pointer-events-none flex h-5 w-5 items-center justify-center rounded-sm bg-accent text-[10px] font-bold text-on-accent">SA</span>
        <b className="pointer-events-none font-semibold max-[1180px]:hidden">StatAxis</b>
      </span>
      <span className="flex w-40 shrink-0 items-center max-[1120px]:w-28">
        <TextInput label="Nombre del proyecto" title={name} className="!border-transparent !bg-transparent hover:!border-line-strong" value={name} onChange={(v) => v.trim() && updateProject({ name: v.trim() })} />
        {dirty && <span title="Cambios sin guardar" className="h-1.5 w-1.5 shrink-0 rounded-full bg-warn" />}
      </span>
      <nav aria-label="Módulos" className="flex h-full items-stretch">
        {MODULES.map((m) => (
          <button
            key={m.id}
            type="button"
            aria-current={module === m.id ? "page" : undefined}
            className={cx("relative px-2.5 hover:bg-hover max-[1120px]:px-2", module === m.id ? "font-semibold after:absolute after:inset-x-2.5 after:bottom-0 after:h-0.5 after:bg-accent" : "text-ink-2")}
            onClick={() => goTo(m.id)}
          >
            {m.label}
          </button>
        ))}
      </nav>
      <div data-tauri-drag-region className="h-full min-w-2 flex-1" />
      <button type="button" className="flex h-6 shrink-0 items-center gap-2 rounded-sm border border-line px-2 text-ink-3 hover:bg-hover" aria-label="Buscar una orden (Ctrl+K)" title="Buscar una orden (Ctrl+K)" onClick={() => useStore.setState({ dialog: "palette" })}>
        <Search size={13} aria-hidden />
        <span className="max-[1240px]:hidden">Buscar</span>
        <kbd className="num text-[10.5px] max-[1120px]:hidden">Ctrl+K</kbd>
      </button>
      <McpPill />
      <button type="button" className="num h-6 shrink-0 whitespace-nowrap rounded-sm border border-line px-2 text-[11.5px] hover:bg-hover" title={`Datos en caché: ${megabytes(memory.cache)} de ${megabytes(memory.budget)}. Pulsa para liberarla.`} onClick={() => void attempt(releaseMemory)}>
        RAM {megabytes(memory.process)}
      </button>
      <IconButton icon={dark ? Sun : Moon} label={dark ? "Tema claro" : "Tema oscuro"} onClick={() => void attempt(() => applySettings({ ...settings, theme: dark ? "light" : "dark" }))} />
      <IconButton icon={Settings2} label="Ajustes" onClick={() => useStore.setState({ dialog: "settings" })} />
      <div className="flex h-full shrink-0">
        {([[Minus, "Minimizar", () => window.minimize()], [Square, "Maximizar o restaurar", () => window.toggleMaximize()], [X, "Cerrar", () => window.close()]] as const).map(([Icon, label, run]) => (
          <button key={label} type="button" aria-label={label} className={cx("flex h-full w-11 items-center justify-center max-[1120px]:w-9", label === "Cerrar" ? "hover:bg-[#c42b1c] hover:text-white" : "hover:bg-hover")} onClick={() => void run()}>
            <Icon size={label === "Cerrar" ? 15 : label === "Minimizar" ? 14 : 11} strokeWidth={1.5} aria-hidden />
          </button>
        ))}
      </div>
    </header>
  );
}
