import { AlertTriangle, CheckCircle2, ChevronDown, OctagonAlert, X, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { localized, t } from "../lib/i18n";
import { editable, parseNumber } from "../lib/format";
import type { Status } from "../lib/types";

export const cx = (...c: (string | false | null | undefined)[]) => c.filter(Boolean).join(" ");

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "primary" | "default" | "ghost" | "danger";
  icon?: LucideIcon;
  active?: boolean;
}
export function Button({ variant = "default", icon: Icon, active, className, children, ...rest }: ButtonProps) {
  return (
    <button
      type="button"
      {...rest}
      className={cx(
        "inline-flex h-[26px] shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-md border px-2.5 transition-colors disabled:opacity-45",
        variant === "primary" && "border-accent bg-accent font-semibold text-on-accent enabled:hover:bg-accent-hover",
        variant === "default" && "border-line-strong bg-surface enabled:hover:bg-hover",
        variant === "ghost" && "border-transparent enabled:hover:bg-hover",
        variant === "danger" && "border-line-strong bg-surface text-bad enabled:hover:bg-bad-soft",
        active && "!border-line-strong !bg-hover",
        className,
      )}
    >
      {Icon && <Icon size={14} strokeWidth={1.75} aria-hidden />}
      {children}
    </button>
  );
}

export function IconButton({ icon: Icon, label, active, className, size = 15, ...rest }: { icon: LucideIcon; label: string; active?: boolean; size?: number } & ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      {...rest}
      className={cx("inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-sm text-ink-2 transition-colors enabled:hover:bg-hover enabled:hover:text-ink disabled:opacity-35", active && "bg-hover text-ink", className)}
    >
      <Icon size={size} strokeWidth={1.75} aria-hidden />
    </button>
  );
}

export function Labeled({ label, help, children, className }: { label: string; help?: string; children: ReactNode; className?: string }) {
  return (
    <label className={cx("block", className)}>
      <span className="mb-1 block text-[11.5px] text-ink-2">{label}</span>
      {children}
      {help && <span className="mt-1 block text-[11px] leading-snug text-ink-3">{help}</span>}
    </label>
  );
}

export function Select({ value, options, onChange, label, disabled, className }: { value: string; options: [string, string][]; onChange: (v: string) => void; label?: string; disabled?: boolean; className?: string }) {
  return (
    <select aria-label={label} className={cx("field pr-1", className)} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
      {!options.some(([v]) => v === value) && <option value={value}>{value || t("Elige…")}</option>}
      {options.map(([v, l]) => (
        <option key={v} value={v}>
          {l}
        </option>
      ))}
    </select>
  );
}

/** Text that is only committed when the field loses focus or on Enter. */
export function TextInput({ value, onChange, label, mono, live, ...rest }: { value: string; onChange: (v: string) => void; label?: string; mono?: boolean; live?: boolean } & Omit<React.InputHTMLAttributes<HTMLInputElement>, "onChange" | "value">) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = () => text !== value && onChange(text);
  return (
    <input
      aria-label={label}
      spellCheck={false}
      {...rest}
      className={cx("field", mono && "num", rest.className)}
      value={text}
      onChange={(e) => {
        setText(e.target.value);
        if (live) onChange(e.target.value);
      }}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
}

export function NumberInput({ value, onChange, optional, integer, min, max, label, placeholder, className }: { value: number | null | undefined; onChange: (v: number | null) => void; optional?: boolean; integer?: boolean; min?: number; max?: number; label?: string; placeholder?: string; className?: string }) {
  const [text, setText] = useState(editable(value));
  const focused = useRef(false);
  useEffect(() => {
    if (!focused.current) setText(editable(value));
  }, [value]);
  const parsed = parseNumber(text);
  const valid = parsed === null ? Boolean(optional) && !text.trim() : (min === undefined || parsed >= min) && (max === undefined || parsed <= max) && (!integer || Number.isInteger(parsed));
  return (
    <input
      aria-label={label}
      inputMode="decimal"
      className={cx("field num text-right", className)}
      value={text}
      placeholder={placeholder}
      aria-invalid={!valid}
      onFocus={() => (focused.current = true)}
      onChange={(e) => {
        const t = e.target.value;
        setText(t);
        const v = parseNumber(t);
        const ok = v === null ? Boolean(optional) && !t.trim() : (min === undefined || v >= min) && (max === undefined || v <= max) && (!integer || Number.isInteger(v));
        if (ok) onChange(v);
      }}
      onBlur={() => {
        focused.current = false;
        setText(editable(value));
      }}
    />
  );
}

export function Slider({ value, min, max, step, onChange, onCommit, label }: { value: number; min: number; max: number; step: number; onChange: (v: number) => void; onCommit?: () => void; label: string }) {
  return (
    <input
      type="range"
      aria-label={label}
      className="h-5 w-full accent-[var(--accent)]"
      {...{ value, min, max, step }}
      onChange={(e) => onChange(Number(e.target.value))}
      onPointerUp={onCommit}
      onKeyUp={onCommit}
    />
  );
}

export function Check({ checked, onChange, children, disabled }: { checked: boolean; onChange: (v: boolean) => void; children: ReactNode; disabled?: boolean }) {
  return (
    <label className={cx("flex min-w-0 items-center gap-2", disabled && "opacity-50")}>
      <input type="checkbox" className="h-3.5 w-3.5 shrink-0 accent-[var(--accent)]" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span className="truncate">{children}</span>
    </label>
  );
}

/** Multiple choice with a filter; suited to dozens of columns. */
export function MultiPick({ options, value, onChange, max = 176 }: { options: string[]; value: string[]; onChange: (v: string[]) => void; max?: number }) {
  const [filter, setFilter] = useState("");
  const shown = options.filter((o) => o.toLowerCase().includes(filter.toLowerCase()));
  const toggle = (o: string, on: boolean) => onChange(on ? [...options.filter((x) => value.includes(x) || x === o)] : value.filter((v) => v !== o));
  if (!options.length) return <p className="text-[11.5px] text-ink-3">{t("No hay columnas de este tipo.")}</p>;
  return (
    <div className="rounded-sm border border-line-strong bg-surface">
      {options.length > 8 && <input aria-label={t("Filtrar columnas")} placeholder={t("Filtrar columnas")} className="h-6 w-full border-b border-line bg-transparent px-2 text-[11.5px]" value={filter} onChange={(e) => setFilter(e.target.value)} />}
      <div className="space-y-1 overflow-y-auto px-2 py-1.5" style={{ maxHeight: max }}>
        {shown.map((o) => (
          <Check key={o} checked={value.includes(o)} onChange={(on) => toggle(o, on)}>
            {o}
          </Check>
        ))}
      </div>
      <div className="flex justify-between border-t border-line px-2 py-0.5 text-[11px] text-ink-3">
        <span className="num">
          {value.length}/{options.length}
        </span>
        <span className="space-x-2">
          <button type="button" className="hover:text-ink" onClick={() => onChange(options)}>{t("Todas")}</button>
          <button type="button" className="hover:text-ink" onClick={() => onChange([])}>{t("Ninguna")}</button>
        </span>
      </div>
    </div>
  );
}

let STATUS: Record<Status, { icon: LucideIcon; label: string; text: string; soft: string }>;
localized(() => {
  STATUS = {
    ok: { icon: CheckCircle2, label: t("Cumple"), text: "text-ok", soft: "bg-ok-soft" },
    warn: { icon: AlertTriangle, label: t("Atención"), text: "text-warn", soft: "bg-warn-soft" },
    violated: { icon: OctagonAlert, label: t("No cumple"), text: "text-bad", soft: "bg-bad-soft" },
  };
});
export const statusStyle = (s: Status) => STATUS[s];
export function StatusIcon({ status, size = 15 }: { status: Status; size?: number }) {
  const { icon: Icon, label, text } = STATUS[status];
  return <Icon size={size} strokeWidth={2} className={cx("shrink-0", text)} role="img" aria-label={label} />;
}

export function Empty({ icon: Icon, title, children }: { icon: LucideIcon; title: string; children?: ReactNode }) {
  return (
    <div className="flex h-full min-h-40 flex-col items-center justify-center gap-2 p-6 text-center">
      <Icon size={26} strokeWidth={1.25} className="text-ink-3" aria-hidden />
      <p className="text-[13.5px] font-semibold">{title}</p>
      {children && <div className="max-w-md text-ink-2">{children}</div>}
    </div>
  );
}

export function Panel({ title, actions, children, className }: { title: string; actions?: ReactNode; children: ReactNode; className?: string }) {
  const [open, setOpen] = useState(true);
  return (
    <section className={cx("border-b border-line", className)}>
      <header className="flex h-8 items-center gap-1 pl-2 pr-1.5">
        <button type="button" aria-expanded={open} className="flex min-w-0 flex-1 items-center gap-1 text-left text-[12px] font-semibold" onClick={() => setOpen(!open)}>
          <ChevronDown size={13} className={cx("shrink-0 text-ink-3 transition-transform", !open && "-rotate-90")} aria-hidden />
          <span className="truncate">{title}</span>
        </button>
        {actions}
      </header>
      {open && <div className="px-3 pb-3">{children}</div>}
    </section>
  );
}

export function Modal({ title, onClose, children, footer, width = 560 }: { title: string; onClose: () => void; children: ReactNode; footer?: ReactNode; width?: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const latest = useRef(onClose);
  latest.current = onClose;
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const first = ref.current?.querySelector<HTMLElement>("[data-autofocus],input,select,textarea,main button");
    first?.focus();
    // Listening on the window also works when a control has lost the focus.
    const key = (e: KeyboardEvent) => e.key === "Escape" && latest.current();
    addEventListener("keydown", key);
    return () => {
      removeEventListener("keydown", key);
      before?.focus?.();
    };
  }, []);
  return (
    <div className="fixed inset-0 z-40 flex items-start justify-center bg-black/30 pt-[9vh]" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="enter card flex max-h-[82vh] max-w-[94vw] flex-col shadow-[0_8px_28px_rgba(0,0,0,0.16)]"
        style={{ width }}
        onKeyDown={(e) => {
          if (e.key === "Tab") {
            const all = [...ref.current!.querySelectorAll<HTMLElement>("button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled)")];
            const edge = e.shiftKey ? all[0] : all[all.length - 1];
            if (document.activeElement === edge) {
              e.preventDefault();
              (e.shiftKey ? all[all.length - 1] : all[0]).focus();
            }
          }
        }}
      >
        <header className="flex h-10 shrink-0 items-center justify-between border-b border-line pl-4 pr-2">
          <h2 className="text-[13.5px] font-semibold">{title}</h2>
          <IconButton icon={X} label={t("Cerrar")} onClick={onClose} />
        </header>
        <main className="min-h-0 flex-1 overflow-y-auto p-4">{children}</main>
        {footer && <footer className="flex shrink-0 items-center justify-end gap-2 border-t border-line px-4 py-2.5">{footer}</footer>}
      </div>
    </div>
  );
}

/** Small floating panel anchored to its trigger. */
export function Popover({ open, onClose, children, width = 320 }: { open: boolean; onClose: () => void; children: ReactNode; width?: number }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) => !ref.current?.parentElement?.contains(e.target as Node) && onClose();
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    addEventListener("mousedown", down);
    addEventListener("keydown", key);
    return () => {
      removeEventListener("mousedown", down);
      removeEventListener("keydown", key);
    };
  }, [open, onClose]);
  if (!open) return null;
  return (
    <div ref={ref} className="enter card absolute right-0 top-full z-30 mt-1.5 text-left shadow-[0_6px_20px_rgba(0,0,0,0.13)]" style={{ width }}>
      {children}
    </div>
  );
}

export type MenuItem = "line" | { label: string; hint?: string; checked?: boolean; disabled?: boolean; run: () => void };
/** Context menu at a point of the window, moved with the arrows. */
export function Menu({ x, y, items, onClose }: { x: number; y: number; items: MenuItem[]; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ left: x, top: y });
  useEffect(() => {
    const b = ref.current!.getBoundingClientRect();
    setAt({ left: Math.max(4, Math.min(x, innerWidth - b.width - 6)), top: Math.max(4, Math.min(y, innerHeight - b.height - 6)) });
    ref.current!.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
    const down = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && onClose();
    addEventListener("mousedown", down, true);
    return () => removeEventListener("mousedown", down, true);
  }, [x, y]);
  return (
    <div
      ref={ref}
      role="menu"
      className="enter card fixed z-50 min-w-52 py-1 shadow-[0_6px_20px_rgba(0,0,0,0.13)]"
      style={at}
      onPointerDown={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        const all = [...ref.current!.querySelectorAll<HTMLElement>("button:not(:disabled)")];
        const i = all.indexOf(document.activeElement as HTMLElement);
        if (e.key === "ArrowDown") all[(i + 1) % all.length]?.focus();
        else if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length]?.focus();
        else if (e.key === "Escape" || e.key === "Tab") onClose();
        else return;
        e.preventDefault();
      }}
    >
      {items.map((m, i) =>
        m === "line" ? (
          <hr key={i} className="my-1 border-line" />
        ) : (
          <button key={i} type="button" role={m.checked === undefined ? "menuitem" : "menuitemradio"} aria-checked={m.checked} disabled={m.disabled} className="flex h-[26px] w-full items-center gap-2 px-3 text-left hover:bg-hover focus:bg-hover disabled:opacity-40" onClick={() => { onClose(); m.run(); }}>
            <span className={cx("flex-1", m.checked && "font-semibold text-accent")}>{m.label}</span>
            {m.hint && <span className="text-[11px] text-ink-3">{m.hint}</span>}
          </button>
        ),
      )}
    </div>
  );
}

export function Tabs<T extends string>({ tabs, value, onChange, label }: { tabs: { id: T; label: string; count?: number }[]; value: T; onChange: (v: T) => void; label: string }) {
  return (
    <div role="tablist" aria-label={label} className="flex h-full items-stretch gap-0.5">
      {tabs.map((t) => (
        <button
          key={t.id}
          type="button"
          role="tab"
          aria-selected={value === t.id}
          className={cx("relative flex items-center gap-1.5 whitespace-nowrap rounded-sm px-2.5 hover:bg-hover max-[1120px]:px-1.5", value === t.id ? "font-semibold text-ink after:absolute after:inset-x-2.5 after:bottom-0 after:h-0.5 after:bg-accent" : "text-ink-2")}
          onClick={() => onChange(t.id)}
        >
          {t.label}
          {t.count !== undefined && t.count > 0 && <span className="num text-[11px] font-normal text-ink-3">{t.count}</span>}
        </button>
      ))}
    </div>
  );
}
