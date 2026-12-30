/**
 * Préférences de la personne, gardées par le serveur pour la suivre sur un
 * autre appareil. Chargées une fois dans un petit magasin : les écrans le
 * lisent et marchent avec les valeurs par défaut avant la réponse.
 */
import { useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { create } from "zustand";
import { api } from "@/lib/api";
import { useAuthStore } from "@/stores/authStore";
import type { Mode } from "./types";

/** Un compte, par opposition à un visiteur. */
export const isMember = (u: { id?: number | null; auth_provider?: string } | null | undefined) =>
  u?.id != null && u.auth_provider !== "guest";
export const useSignedIn = () => useAuthStore((s) => isMember(s.user));

/** Noms affichés des trois modes de réponse. */
export const MODE_LABEL: Record<Mode, string> = { Quick: "Rapide", Thorough: "Approfondi", Research: "Recherche" };

export interface UiPrefs {
  followups: boolean;
  tab_complete: boolean;
  usage_line: boolean;
  skill_offers: boolean;
  toasts: boolean;
  reasoning: boolean;
  default_mode: Mode;
}

export interface KindInfo {
  kind: string;
  label: string;
  description: string;
  who: string;
}

export interface Preferences {
  notify: Record<string, boolean>;
  ui: UiPrefs;
  kinds: KindInfo[];
}

/** Mêmes valeurs par défaut que le serveur. */
export const UI_DEFAULTS: UiPrefs = {
  followups: true,
  tab_complete: true,
  usage_line: true,
  skill_offers: true,
  toasts: true,
  reasoning: true,
  default_mode: "Thorough",
};

interface PrefsState {
  loaded: boolean;
  ui: UiPrefs;
  notify: Record<string, boolean>;
  kinds: KindInfo[];
  load: (p: Preferences) => void;
}

export const usePrefs = create<PrefsState>((set) => ({
  loaded: false,
  ui: UI_DEFAULTS,
  notify: {},
  kinds: [],
  load: (p) => set({ loaded: true, ui: { ...UI_DEFAULTS, ...p.ui }, notify: p.notify ?? {}, kinds: p.kinds ?? [] }),
}));

/** Une préférence d'affichage. */
export function useUi<K extends keyof UiPrefs>(key: K): UiPrefs[K] {
  return usePrefs((s) => s.ui[key]);
}

/** Un genre est actif tant que la personne ne l'a pas coupé. */
export const kindOn = (notify: Record<string, boolean>, kind: string) => notify[kind] !== false;

export const prefsKey = ["me", "preferences"] as const;

/** Charge les préférences dans le magasin. Un visiteur garde les valeurs par défaut. */
export function useLoadPreferences() {
  const load = usePrefs((s) => s.load);
  const enabled = useSignedIn();
  const q = useQuery({ queryKey: prefsKey, queryFn: () => api.get<Preferences>("/me/preferences"), staleTime: 5 * 60_000, retry: 1, enabled });
  useEffect(() => {
    if (q.data) load(q.data);
  }, [q.data, load]);
  return q;
}

/** Enregistre un changement ; l'écran change tout de suite et revient en arrière si le serveur refuse. */
export function useSavePreferences() {
  const qc = useQueryClient();
  return async (patch: { ui?: Partial<UiPrefs>; notify?: Record<string, boolean> }) => {
    const before = usePrefs.getState();
    usePrefs.setState({
      ui: { ...before.ui, ...(patch.ui ?? {}) },
      notify: { ...before.notify, ...(patch.notify ?? {}) },
    });
    try {
      const p = await api.patch<Preferences>("/me/preferences", patch);
      usePrefs.getState().load(p);
      qc.setQueryData(prefsKey, p);
      return p;
    } catch (e) {
      usePrefs.setState({ ui: before.ui, notify: before.notify });
      throw e;
    }
  };
}
