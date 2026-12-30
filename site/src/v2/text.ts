/** Petits textes communs : nombres et durées à la française, raccourcis clavier. */
import { modKey } from "./mdedit";

/** « 3 documents », « 1 page » : en français, 0 et 1 restent au singulier. */
export const count = (n: number, one: string, many = one + "s") => `${n.toLocaleString("fr-FR")} ${Math.abs(n) >= 2 ? many : one}`;

/** 800 -> "< 1 s", 41000 -> "41 s", 65000 -> "1 min 05 s" */
export function duration(ms: number): string {
  if (ms < 1000) return "< 1 s";
  const s = Math.round(ms / 1000);
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, "0")} s`;
}

/** "⌘K" sur un Mac, "Ctrl+K" ailleurs ; avec Maj : "⌘⇧O" ou "Ctrl+Maj+O". */
export function shortcut(key: string, shift = false): string {
  return modKey() === "⌘" ? `⌘${shift ? "⇧" : ""}${key}` : `Ctrl+${shift ? "Maj+" : ""}${key}`;
}

/** Texte à comparer dans une recherche : « Durée » et « duree » se valent, comme « d’un » et « d'un ». */
export const fold = (s: string) => s.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/’/g, "'").trim();

/** Message d'une erreur attrapée, ou la phrase de secours. */
export const messageOf = (e: unknown, fallback: string) => (e instanceof Error && e.message) || fallback;
