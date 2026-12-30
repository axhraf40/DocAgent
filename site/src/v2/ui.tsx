/** Small shared pieces of the v2 UI: icons, the Esc layer stack, menus. */
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { LucideIcon } from "lucide-react";

/** Lucide icon at the design size (16, stroke 1.5); `big` for 20. */
export function Ic({ icon: I, big, className = "" }: { icon: LucideIcon; big?: boolean; className?: string }) {
  return <I className={`i ${big ? "i20" : ""} ${className}`} size={big ? 20 : 16} strokeWidth={1.5} aria-hidden />;
}

// ---------------------------------------------------------------------------
// Esc closes the topmost layer first (H3): palette/menu/dialog, then the
// popover, then the context pane.
// ---------------------------------------------------------------------------
type Layer = { close: () => void; level: number };
const layers: Layer[] = [];

export const LEVEL = { pane: 1, popover: 2, menu: 3, dialog: 4 } as const;

if (typeof window !== "undefined") {
  window.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || !layers.length) return;
    const top = layers.reduce((a, b) => (b.level >= a.level ? b : a));
    e.preventDefault();
    e.stopPropagation();
    top.close();
  });
}

/** Register a closable layer while `open` is true. */
export function useLayer(open: boolean, level: number, close: () => void) {
  const ref = useRef(close);
  ref.current = close;
  useEffect(() => {
    if (!open) return;
    const l: Layer = { level, close: () => ref.current() };
    layers.push(l);
    return () => {
      const i = layers.indexOf(l);
      if (i >= 0) layers.splice(i, 1);
    };
  }, [open, level]);
}

// ---------------------------------------------------------------------------
// Menu anchored to a button
// ---------------------------------------------------------------------------
export interface MenuItem {
  label: string;
  icon?: LucideIcon;
  desc?: string;
  on?: boolean;
  disabled?: boolean;
  danger?: boolean;
  onSelect: () => void;
}

/** Un panneau placé près d'un bouton : Échap ou un clic ailleurs le ferme. */
export function Floating({
  anchor, onClose, align = "left", up = false, width = 240, children, ...rest
}: {
  anchor: HTMLElement;
  onClose: () => void;
  align?: "left" | "right";
  up?: boolean;
  width?: number;
  children: ReactNode;
} & Omit<React.HTMLAttributes<HTMLDivElement>, "children">) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<React.CSSProperties>({ left: -9999, top: -9999 });
  useLayer(true, LEVEL.menu, onClose);

  useLayoutEffect(() => {
    const r = anchor.getBoundingClientRect();
    const h = ref.current?.offsetHeight ?? 0;
    const w = ref.current?.offsetWidth ?? 0;
    const left = Math.max(8, Math.min(align === "right" ? r.right - w : r.left, innerWidth - w - 8));
    // au-dessus : tenu par le bas, pour rester collé au bouton quand sa hauteur change
    const above = up || r.bottom + 4 + h > innerHeight - 8;
    if (above && r.top - h - 4 >= 8) setPos({ left, bottom: innerHeight - r.top + 4 });
    else setPos({ left, top: Math.max(8, Math.min(r.bottom + 4, innerHeight - h - 8)) });
  }, [anchor, align, up]);

  useEffect(() => {
    const down = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node) && !anchor.contains(e.target as Node)) onClose();
    };
    document.addEventListener("mousedown", down);
    return () => document.removeEventListener("mousedown", down);
  }, [anchor, onClose]);

  return (
    <div ref={ref} className="menu" style={{ width: `min(${width}px, calc(100vw - 16px))`, ...pos }} {...rest}>
      {children}
    </div>
  );
}

export function Menu({ anchor, items, onClose, header, ...place }: {
  anchor: HTMLElement;
  items: (MenuItem | "sep")[];
  onClose: () => void;
  header?: string;
  align?: "left" | "right";
  up?: boolean;
  width?: number;
}) {
  const box = useRef<HTMLDivElement>(null);
  const buttons = () => Array.from(box.current?.querySelectorAll<HTMLButtonElement>("button.mi:not(:disabled)") ?? []);
  useEffect(() => {
    const opener = anchor;
    buttons()[0]?.focus();
    // Échap rend le focus au bouton qui a ouvert le menu
    return () => {
      if (!document.activeElement || document.activeElement === document.body) opener.focus();
    };
  }, [anchor]);

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const list = buttons();
    const i = list.indexOf(document.activeElement as HTMLButtonElement);
    list[(i + (e.key === "ArrowDown" ? 1 : -1) + list.length) % list.length]?.focus();
  };

  return (
    <Floating anchor={anchor} onClose={onClose} role="menu" onKeyDown={onKey} {...place}>
      <div ref={box}>
        {header && <div className="mhd">{header}</div>}
        {items.map((it, i) =>
          it === "sep" ? (
            <div key={i} className="msep" />
          ) : (
            <button
              key={i}
              role="menuitem"
              disabled={it.disabled}
              className={`mi ${it.desc ? "two" : ""} ${it.on ? "on" : ""}`}
              style={it.danger ? { color: "var(--danger)" } : undefined}
              onClick={() => {
                onClose();
                it.onSelect();
              }}
            >
              {it.icon && <Ic icon={it.icon} />}
              <span style={{ flex: 1, minWidth: 0 }}>
                {it.label}
                {it.desc && <span className="d">{it.desc}</span>}
              </span>
            </button>
          ),
        )}
      </div>
    </Floating>
  );
}

/** A button that opens a Menu. */
export function MenuButton({
  children,
  className,
  items,
  label,
  ...menu
}: {
  children: ReactNode;
  className: string;
  items: (MenuItem | "sep")[];
  label?: string;
  header?: string;
  align?: "left" | "right";
  up?: boolean;
  width?: number;
}) {
  const [el, setEl] = useState<HTMLElement | null>(null);
  return (
    <>
      <button
        className={className}
        aria-haspopup="menu"
        aria-expanded={!!el}
        aria-label={label}
        title={label}
        onClick={(e) => setEl(el ? null : e.currentTarget)}
      >
        {children}
      </button>
      {el && <Menu anchor={el} items={items} onClose={() => setEl(null)} {...menu} />}
    </>
  );
}

/** Date courte pour les listes : "16:36", "Hier", "3 déc.". */
export function when(iso: string): string {
  if (!iso) return "";
  const d = new Date(iso.endsWith("Z") || iso.includes("+") ? iso : iso + "Z");
  const now = new Date();
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 86_400_000);
  if (diff === 0) return d.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });
  if (diff === 1) return "Hier";
  const sameYear = d.getFullYear() === now.getFullYear();
  return d.toLocaleDateString("fr-FR", { day: "numeric", month: "short", ...(sameYear ? {} : { year: "numeric" }) });
}

/** Sidebar group for a chat by last activity (02 §4). */
export function groupOf(iso: string): string {
  const d = new Date(iso.endsWith("Z") || iso.includes("+") ? iso : iso + "Z");
  const now = new Date();
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const t = d.getTime();
  if (t >= start) return "Aujourd'hui";
  if (t >= start - 86_400_000) return "Hier";
  if (t >= start - 7 * 86_400_000) return "7 derniers jours";
  if (t >= start - 30 * 86_400_000) return "30 derniers jours";
  return "Plus ancien";
}

/** Modal dialog (03 §5.8): Esc or the scrim closes it; focus starts on the first field or button. */
export function Dialog({ title, children, onClose }: { title: string; children: ReactNode; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayer(true, LEVEL.dialog, onClose);
  useEffect(() => {
    const el = ref.current?.querySelector<HTMLElement>("input, textarea, button.pri, button");
    el?.focus();
  }, []);
  return (
    <>
      <div className="ovl" onClick={onClose} />
      <div className="dlg" role="dialog" aria-modal="true" aria-label={title} ref={ref}>
        <h2>{title}</h2>
        {children}
      </div>
    </>
  );
}

/** A dialog asking for one line of text (rename, new workspace). */
export function PromptDialog({
  title, label, initial = "", help, action, onSubmit, onClose, placeholder,
}: {
  title: string; label: string; initial?: string; help?: string; action: string; placeholder?: string;
  onSubmit: (v: string) => void | Promise<unknown>; onClose: () => void;
}) {
  const id = useId();
  const [v, setV] = useState(initial);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    if (!v.trim() || busy) return;
    setBusy(true);
    try {
      await onSubmit(v.trim());
      onClose();
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog title={title} onClose={onClose}>
      {help && <p className="t2" style={{ marginBottom: 16 }}>{help}</p>}
      <label htmlFor={id} style={{ display: "block", fontWeight: 500, marginBottom: 4 }}>{label}</label>
      <input
        id={id}
        className="input"
        style={{ maxWidth: "none" }}
        value={v}
        placeholder={placeholder}
        onChange={(e) => setV(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && submit()}
        maxLength={200}
      />
      <div className="row" style={{ marginTop: 24 }}>
        <span className="grow" />
        <button className="btn ghost" onClick={onClose}>Annuler</button>
        <button className="btn pri" onClick={submit} disabled={!v.trim() || busy}>{action}</button>
      </div>
    </Dialog>
  );
}

/** Confirm a destructive action. */
export function ConfirmDialog({
  title, body, action, danger = true, onConfirm, onClose,
}: { title: string; body: ReactNode; action: string; danger?: boolean; onConfirm: () => void; onClose: () => void }) {
  return (
    <Dialog title={title} onClose={onClose}>
      <p className="t2">{body}</p>
      <div className="row" style={{ marginTop: 24 }}>
        <span className="grow" />
        <button className="btn ghost" onClick={onClose}>Annuler</button>
        <button className="btn pri" style={danger ? { background: "var(--danger)" } : undefined} onClick={() => (onConfirm(), onClose())}>{action}</button>
      </div>
    </Dialog>
  );
}
