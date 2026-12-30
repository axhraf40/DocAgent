/**
 * Taille du contexte : la place prise dans la mémoire du modèle par la
 * dernière réponse. Le total est exact quand le fournisseur le donne, sinon
 * estimé ; le détail par partie est toujours une estimation. Ce que le serveur
 * ne sait pas (null ou 0) n'est pas affiché.
 */
import type { ContextMeter, ContextPartKey, V2Message } from "./types";
import { fmtTokens, plural, shortModel } from "./usage";

export type ContextLevel = "ok" | "high" | "full";

export interface ContextRow {
  key: ContextPartKey;
  label: string;
  tokens: number;
  /** part de la fenêtre (ou de la demande si la fenêtre est inconnue), de 0 à 1 */
  share: number;
  pct: string;
}

export interface ContextNote {
  tone: "warn" | "info";
  text: string;
}

export interface ContextView {
  /** « 60 % utilisés », ou « 12,4 k jetons » si la fenêtre est inconnue */
  headline: string;
  /** « 241 k sur 400 k jetons » */
  amount: string;
  /** texte court du bouton */
  short: string;
  percent: number | null;
  level: ContextLevel;
  /** morceaux de la barre, sans la place libre */
  segments: { key: ContextPartKey; share: number }[];
  rows: ContextRow[];
  notes: ContextNote[];
  tools: ContextMeter["tools"];
  toolCount: number;
  model: string;
  aria: string;
}

const LABEL: Record<ContextPartKey, string> = {
  messages: "Conversation", results: "Pages et résultats", tools: "Outils intégrés", mcp: "Outils connectés",
  skills: "Compétences", system: "Consignes", reserved: "Place réservée à la réponse", free: "Place libre",
};
export const HIGH = 80;
export const FULL = 95;

const percentText = (p: number, digits: number) => `${p.toLocaleString("fr-FR", { minimumFractionDigits: digits, maximumFractionDigits: digits })}\u00a0%`;
const pct = (share: number) => (share < 0.001 ? "<\u00a00,1\u00a0%" : percentText(share * 100, 1));
const whole = (p: number) => (p > 0 && p < 1 ? "<\u00a01\u00a0%" : percentText(p, 0));

/** La mesure de la réponse la plus récente qui en a une. */
export function latestContext(messages: readonly V2Message[]): ContextMeter | undefined {
  for (let i = messages.length - 1; i >= 0; i--) {
    const c = messages[i].role === "assistant" ? messages[i].usage?.context : undefined;
    if (c) return c;
  }
  return undefined;
}

export function contextView(c: ContextMeter): ContextView {
  const percent = c.window && c.percent != null ? c.percent : null;
  const approx = c.exact ? "" : "≈";
  const base = percent !== null ? c.window! : Math.max(1, c.used);
  const rows: ContextRow[] = (c.parts ?? [])
    .filter((p) => p.tokens > 0)
    .map((p) => ({ ...p, label: LABEL[p.key] ?? p.label, share: p.tokens / base, pct: pct(p.tokens / base) }));
  const level: ContextLevel =
    c.truncated || (percent !== null && percent >= FULL) ? "full" : percent !== null && percent >= HIGH ? "high" : "ok";

  const notes: ContextNote[] = [];
  const note = (tone: ContextNote["tone"], text: string) => notes.push({ tone, text });
  if (c.truncated) {
    note("warn", "La demande dépassait la place disponible\u00a0: le modèle n'en a pas lu le début. Choisissez moins de documents ou commencez une nouvelle conversation.");
  } else if (level !== "ok") {
    note("warn", "Le modèle est presque plein. Posez une question plus courte, choisissez moins de documents ou commencez une nouvelle conversation.");
  }
  if (c.history_dropped > 0) {
    const kept = c.history_sent > 0 ? `\u00a0: chaque question emporte les ${c.history_sent} derniers` : "";
    note("info", `${plural(c.history_dropped, "message ancien n'a pas été transmis", "messages anciens n'ont pas été transmis")}${kept}.`);
  }
  note("info", c.exact ? "Total donné par le fournisseur du modèle\u00a0; le détail par partie est une estimation." : "Total et détail estimés d'après la longueur des textes.");
  if (percent === null) note("info", "La place totale de ce modèle n'est pas connue.");
  if (c.requests > 1) note("info", `Mesure du plus grand des ${c.requests} appels au modèle de cette réponse.`);

  const used = approx + fmtTokens(c.used);
  const share = percent !== null ? approx + whole(percent) : "";
  return {
    headline: share ? `${share} utilisés` : `${used} jetons`,
    amount: share ? `${used} sur ${fmtTokens(c.window!)} jetons` : `${used} jetons`,
    short: share || used,
    percent,
    level,
    segments: rows.filter((r) => r.key !== "free").map((r) => ({ key: r.key, share: r.share })),
    rows,
    notes,
    tools: c.tools ?? [],
    toolCount: c.tool_count ?? 0,
    model: shortModel(c.model),
    aria: share
      ? `Contexte du modèle\u00a0: ${share} utilisés, ${used} sur ${fmtTokens(c.window!)} jetons`
      : `Contexte du modèle\u00a0: ${used} jetons`,
  };
}
