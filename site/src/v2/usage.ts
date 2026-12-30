/**
 * Consommation : la ligne sous une réponse, l'avertissement au-dessus de la
 * zone de question, et les petites fonctions qui écrivent nombres et dates en
 * français. Les modèles sont gratuits : on compte des appels, jamais un prix.
 */
import type { Budget, Usage } from "./types";

// ---------------------------------------------------------------------------
// Nombres et dates en français
// ---------------------------------------------------------------------------

export const num = (n: number) => n.toLocaleString("fr-FR");

/** 0 et 1 au singulier : "1 fichier", "3 fichiers", "0 outil". */
export const plural = (n: number, one: string, many = `${one}s`) => `${num(n)} ${n < 2 ? one : many}`;

/** Une date du serveur, en UTC même si elle ne le dit pas. */
export const parseDate = (iso: string) => new Date(/(Z|[+-]\d\d:?\d\d)$/.test(iso) ? iso : `${iso}Z`);

export const fmtDate = (iso: string) => parseDate(iso).toLocaleDateString("fr-FR");

/** Pour l'intérieur d'une phrase : "à 16:36", "hier", "le 3 déc.". */
export function dayText(iso: string, now: Date = new Date()): string {
  const d = parseDate(iso);
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 86_400_000);
  if (diff === 0) return `à ${d.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" })}`;
  if (diff === 1) return "hier";
  const year = d.getFullYear() === now.getFullYear() ? undefined : "numeric";
  return `le ${d.toLocaleDateString("fr-FR", { day: "numeric", month: "short", year })}`;
}

/** 820 -> "820", 12400 -> "12,4 k", 1250000 -> "1,25 M". */
export function fmtTokens(n: number): string {
  if (n < 1000) return String(n);
  const [value, digits, unit] = n < 1_000_000 ? [n / 1000, n >= 100_000 ? 0 : 1, "k"] : [n / 1_000_000, 2, "M"];
  return `${value.toLocaleString("fr-FR", { maximumFractionDigits: digits as number })}\u00a0${unit}`;
}

/** "google/gemma-4-31b-it:free" -> "gemma-4-31b-it" */
export function shortModel(model: string | null | undefined): string {
  return model ? model.replace(/^(nvidia|gemini):/, "").replace(/^.*\//, "").replace(/:free$/, "") : "Modèle";
}

// ---------------------------------------------------------------------------
// Ligne sous une réponse
// ---------------------------------------------------------------------------

export interface UsageLine {
  text: string;
  /** détails de l'infobulle */
  title: string;
  kind: Usage["billing"];
}

/** Null quand le serveur n'a rien mesuré. */
export function usageLine(u: Usage | null | undefined): UsageLine | null {
  if (!u) return null;
  const input = (u.input_tokens ?? 0) + (u.cache_read_tokens ?? 0) + (u.cache_write_tokens ?? 0);
  const output = u.output_tokens ?? 0;
  const seconds = (u.latency_ms ?? 0) / 1000;
  if (!(input + output) && !(u.model && seconds)) return null;
  const rate = seconds > 0 ? output / seconds : 0;
  const text = [
    shortModel(u.model),
    input + output ? `${fmtTokens(input + output)} jetons` : "",
    rate ? `≈${rate.toLocaleString("fr-FR", { maximumFractionDigits: rate < 10 ? 1 : 0 })} jetons/s` : "",
    seconds ? `${seconds.toLocaleString("fr-FR", { maximumFractionDigits: seconds < 10 ? 1 : 0 })} s` : "",
    "gratuit",
  ];
  const title = [
    input ? `${num(input)} jetons lus` : "",
    output ? `${num(output)} jetons écrits` : "",
    "Modèle gratuit\u00a0: chaque appel compte dans la limite du jour",
  ];
  return { kind: u.billing, text: text.filter(Boolean).join(" · "), title: title.filter(Boolean).join("\n") };
}

// ---------------------------------------------------------------------------
// Limite gratuite du jour
// ---------------------------------------------------------------------------

/** Ce que le serveur ajoute à /me/usage et à /workspaces/{ws}/budget. */
export interface DayCalls {
  calls_today?: number | null;
  calls_limit?: number | null;
}

/** Part à partir de laquelle on prévient. */
export const NEARLY = 0.8;

export function dayLevel(c: DayCalls): "ok" | "warn" | "exceeded" | null {
  if (c.calls_today == null || !c.calls_limit) return null;
  const ratio = c.calls_today / c.calls_limit;
  return ratio >= 1 ? "exceeded" : ratio >= NEARLY ? "warn" : "ok";
}

/** Heure locale où le compteur repart : minuit en temps universel. */
export function resetTime(now: Date = new Date()): string {
  const next = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() + 1));
  return next.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });
}

export interface Banner {
  level: "warn" | "exceeded";
  /** les questions sont en pause jusqu'à la remise à zéro */
  blocked: boolean;
  text: string;
  /** masqué jusqu'au niveau suivant ou jusqu'au lendemain */
  dismissKey: string;
  dismissible: boolean;
}

/** Avertissement au-dessus de la zone de question ; null loin de la limite ou s'il a été masqué. */
export function budgetBanner(b: (Budget & DayCalls) | null | undefined, dismissed?: string | null, now: Date = new Date()): Banner | null {
  const level = b ? dayLevel(b) : null;
  if (!b || !level || level === "ok") return null;
  const limit = b.calls_limit!;
  const blocked = level === "exceeded" && !!b.blocked;
  const at = resetTime(now);
  const text =
    level === "warn"
      ? `${plural(b.calls_today!, "appel gratuit utilisé", "appels gratuits utilisés")} sur ${num(limit)} aujourd'hui. Le compteur repart à zéro à ${at}.`
      : `Les ${num(limit)} appels gratuits du jour sont utilisés. ${blocked ? `Vous pourrez poser de nouvelles questions à partir de ${at}.` : `Les réponses peuvent échouer jusqu'à ${at}.`}`;
  const dismissKey = `${level}:${now.toISOString().slice(0, 10)}`;
  if (!blocked && dismissed === dismissKey) return null;
  return { level, blocked, text, dismissKey, dismissible: !blocked };
}
