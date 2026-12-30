/**
 * Notifications : les compteurs de la cloche, le flux en direct et les
 * fonctions simples du panneau. Le flux est lu avec fetch pour voir le code
 * 401 et s'arrêter, ce qu'EventSource ne permet pas.
 *
 * « unseen » est le nombre affiché sur la cloche (nouveau depuis sa dernière
 * ouverture) ; « unread » est ce qui n'est pas encore lu.
 */
import { create } from "zustand";
import { BASE_URL } from "@/lib/api";
import { parseDate } from "./usage";

export type Level = "info" | "success" | "warning" | "error";

export interface Notification {
  id: number;
  kind: string;
  level: Level;
  title: string;
  body: string | null;
  link: string | null;
  workspace_id: number | null;
  data: Record<string, unknown>;
  count: number;
  created_at: string;
  read: boolean;
}

export interface Counts {
  unread: number;
  unseen: number;
}

export interface Listing extends Counts {
  items: Notification[];
  more: boolean;
}

// ---------------------------------------------------------------------------
// Fonctions simples
// ---------------------------------------------------------------------------

/** La pastille : rien pour 0, « 9+ » au-dessus de neuf. */
export function badgeText(unseen: number): string | null {
  if (!unseen || unseen < 0) return null;
  return unseen > 9 ? "9+" : String(unseen);
}

/**
 * Un lien du serveur, prêt à être ouvert : « /w/~/... » désigne l'espace
 * ouvert, à défaut le premier espace, sinon rien. Un lien extérieur est refusé.
 */
export function resolveLink(link: string | null | undefined, ws: number | null, fallbackWs?: number | null): string | null {
  if (!link || !link.startsWith("/") || link.startsWith("//")) return null;
  if (!link.startsWith("/w/~")) return link;
  const target = ws ?? fallbackWs ?? null;
  return target ? `/w/${target}${link.slice(4)}` : null;
}

const DAY = 86_400_000;
const GROUPS = ["Aujourd'hui", "Hier", "Plus ancien"] as const;
type Group = (typeof GROUPS)[number];

/** Le groupe d'une date, selon le calendrier du lecteur. */
export function dayGroup(iso: string, now: Date = new Date()): Group {
  const t = parseDate(iso);
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (t.getTime() >= start) return GROUPS[0];
  if (t.getTime() >= start - DAY) return GROUPS[1];
  return GROUPS[2];
}

/** Les notifications par groupe, la plus récente d'abord, sans groupe vide. */
export function groupByDay(items: readonly Notification[], now: Date = new Date()): [string, Notification[]][] {
  const out: Record<Group, Notification[]> = { "Aujourd'hui": [], Hier: [], "Plus ancien": [] };
  for (const n of [...items].sort((a, b) => b.created_at.localeCompare(a.created_at) || b.id - a.id)) {
    out[dayGroup(n.created_at, now)].push(n);
  }
  return GROUPS.filter((g) => out[g].length).map((g) => [g, out[g]]);
}

/** « à l'instant », « il y a 5 min », « il y a 3 h », « il y a 2 j », ou une date. */
export function ago(iso: string, now: Date = new Date()): string {
  const s = Math.max(0, (now.getTime() - parseDate(iso).getTime()) / 1000);
  if (s < 60) return "à l'instant";
  if (s < 3600) return `il y a ${Math.floor(s / 60)}\u00a0min`;
  if (s < 86400) return `il y a ${Math.floor(s / 3600)}\u00a0h`;
  if (s < 7 * 86400) return `il y a ${Math.floor(s / 86400)}\u00a0j`;
  return parseDate(iso).toLocaleDateString("fr-FR", { month: "short", day: "numeric" });
}

/** Ajoute ou remplace (une notification regroupée garde son numéro), la plus récente d'abord. */
export function upsert(items: readonly Notification[], n: Notification): Notification[] {
  return [n, ...items.filter((x) => x.id !== n.id)].sort((a, b) => b.created_at.localeCompare(a.created_at) || b.id - a.id);
}

export interface SseEvent {
  event: string;
  data: string;
}

/** Découpe un flux text/event-stream en événements complets, et ce qui reste. */
export function parseSse(buffer: string): { events: SseEvent[]; rest: string } {
  const events: SseEvent[] = [];
  const text = buffer.replace(/\r\n/g, "\n");
  const blocks = text.split("\n\n");
  const rest = blocks.pop() ?? "";
  for (const block of blocks) {
    let event = "message";
    const data: string[] = [];
    for (const line of block.split("\n")) {
      if (!line || line.startsWith(":")) continue;
      const i = line.indexOf(":");
      const field = i < 0 ? line : line.slice(0, i);
      const value = i < 0 ? "" : line.slice(i + 1).replace(/^ /, "");
      if (field === "event") event = value;
      else if (field === "data") data.push(value);
    }
    if (data.length) events.push({ event, data: data.join("\n") });
  }
  return { events, rest };
}

/** Attente avant de se reconnecter : 1 s, 2 s, 4 s … jusqu'à 30 s. */
export const backoff = (attempt: number) => Math.min(30_000, 1000 * 2 ** Math.max(0, attempt));

// ---------------------------------------------------------------------------
// État en direct
// ---------------------------------------------------------------------------

interface NotifyState extends Counts {
  /** le flux est ouvert */
  connected: boolean;
  /** le serveur envoie bien les nouveautés en direct */
  live: boolean;
  /** augmente à chaque notification : les listes ouvertes se rechargent */
  version: number;
  setCounts: (c: Partial<Counts>) => void;
  set: (p: Partial<Omit<NotifyState, "set" | "setCounts">>) => void;
}

export const useNotify = create<NotifyState>((set) => ({
  unread: 0,
  unseen: 0,
  connected: false,
  live: false,
  version: 0,
  setCounts: (c) =>
    set((s) => ({ unread: typeof c.unread === "number" ? c.unread : s.unread, unseen: typeof c.unseen === "number" ? c.unseen : s.unseen })),
  set: (p) => set(p),
}));

export interface StreamHandlers {
  onNotification: (n: Notification) => void;
  /** sur un refus 401 ou 403 : on n'insiste pas */
  onDenied?: () => void;
}

/** Quand le flux est coupé : compteurs relus chaque minute. */
export const POLL_MS = 60_000;

/** Garde le flux ouvert, se reconnecte, relit les compteurs s'il est coupé. Rend une fonction qui arrête tout. */
export function startNotifications(h: StreamHandlers, opts: { fetch?: typeof fetch; base?: string } = {}): () => void {
  const f = opts.fetch ?? fetch.bind(window);
  const base = opts.base ?? BASE_URL;
  const st = useNotify.getState();
  let stopped = false;
  let attempt = 0;
  let ctrl: AbortController | null = null;
  let retry: ReturnType<typeof setTimeout> | null = null;
  let poll: ReturnType<typeof setInterval> | null = null;

  const pollCounts = async () => {
    try {
      const r = await f(`${base}/notifications/counts`);
      const c = r.ok ? await r.json() : null;
      // les compteurs du flux sont plus récents qu'une réponse déjà en route
      if (c && !useNotify.getState().connected) st.setCounts(c);
    } catch {
      /* hors ligne : nouvel essai plus tard */
    }
  };
  const startPolling = () => {
    if (poll || stopped) return;
    poll = setInterval(pollCounts, POLL_MS);
  };
  const stopPolling = () => {
    if (poll) clearInterval(poll);
    poll = null;
  };

  const handle = (e: SseEvent) => {
    let data: Record<string, unknown>;
    try {
      data = JSON.parse(e.data);
    } catch {
      return;
    }
    if (e.event === "hello" || e.event === "counts") {
      useNotify.getState().setCounts(data as Partial<Counts>);
      useNotify.getState().set({ live: !!data.live });
    } else if (e.event === "notification") {
      useNotify.getState().set({ version: useNotify.getState().version + 1 });
      h.onNotification(data as unknown as Notification);
    }
  };

  const connect = async () => {
    if (stopped) return;
    ctrl = new AbortController();
    try {
      const r = await f(`${base}/notifications/stream`, { headers: { Accept: "text/event-stream" }, signal: ctrl.signal });
      if (r.status === 401 || r.status === 403) {
        useNotify.getState().set({ connected: false });
        stopPolling();
        h.onDenied?.();
        return;
      }
      if (!r.ok || !r.body) throw new Error(`stream ${r.status}`);
      attempt = 0;
      useNotify.getState().set({ connected: true });
      stopPolling();
      const reader = r.body.getReader();
      const dec = new TextDecoder();
      let buf = "";
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        buf += dec.decode(value, { stream: true });
        const { events, rest } = parseSse(buf);
        buf = rest;
        events.forEach(handle);
      }
      throw new Error("stream closed");
    } catch {
      if (stopped) return;
      useNotify.getState().set({ connected: false });
      startPolling();
      retry = setTimeout(connect, backoff(attempt++));
    }
  };

  void pollCounts();
  void connect();
  return () => {
    stopped = true;
    ctrl?.abort();
    if (retry) clearTimeout(retry);
    stopPolling();
    useNotify.getState().set({ connected: false });
  };
}
