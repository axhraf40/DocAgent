/**
 * Compte ouvert dans ce navigateur. La session est un cookie HttpOnly posé par
 * le serveur : aucun jeton n'est lisible ici. GET /auth/me décrit la personne,
 * visiteur compris.
 */
import { create } from "zustand";

export interface AuthUser {
  id: number | null;
  email: string;
  name: string;
  is_admin: boolean;
  auth_provider?: "local" | "google" | "guest";
  /** visiteur sans compte */
  guest?: boolean;
  /** questions gratuites qui restent à un visiteur ; null pour un compte */
  guest_left?: number | null;
}

export interface AuthConfig {
  mode: "cookie";
  google: boolean;
  signup: boolean;
}

interface AuthState {
  user: AuthUser | null;
  config: AuthConfig | null;
  setUser: (user: AuthUser | null) => void;
  setConfig: (config: AuthConfig) => void;
}

export const useAuthStore = create<AuthState>((set) => ({
  user: null,
  config: null,
  setUser: (user) => set({ user }),
  setConfig: (config) => set({ config }),
}));

/** Vrai pour un visiteur sans compte. */
export const useGuest = () => useAuthStore((s) => !!s.user?.guest);

/** Page de connexion ou d'inscription, qui ramène ensuite à la page actuelle. */
export function accountUrl(page: "login" | "signup"): string {
  return `/${page}?next=${encodeURIComponent(window.location.pathname + window.location.search)}`;
}

export const goToLogin = () => window.location.assign(accountUrl("login"));
