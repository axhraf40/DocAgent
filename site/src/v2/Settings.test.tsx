// @vitest-environment jsdom
/** Paramètres : sections par ?s=, compte (nom, mot de passe, jetons, déconnexion
 *  ici et partout), préférences gardées sur le serveur et remises en place si
 *  l'envoi échoue, notifications, utilisation et limite du jour, espace
 *  (propriétaire, éditeur, lecteur), membres. Puis l'effet des préférences
 *  dans la conversation. */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter, useLocation } from "react-router-dom";
import { ApiError, api } from "@/lib/api";
import { toast } from "sonner";
import { useAuthStore } from "@/stores/authStore";
import { useThemeStore } from "@/stores/useThemeStore";
import { UsageLine } from "./Answer";
import { Composer, useMode } from "./Composer";
import { SettingsPage, sectionOf } from "./Settings";
import { usePrefs, UI_DEFAULTS, useLoadPreferences, type Preferences } from "./prefs";
import type { V2Message } from "./types";

/** Écrits au même endroit avant et après la traduction de la zone de question. */
const MODE_KEYS = ["nexusrag_v2_mode", "docagent_mode"];
const lastMode = (m: string) => MODE_KEYS.forEach((k) => localStorage.setItem(k, m));
const savedMode = () => MODE_KEYS.map((k) => localStorage.getItem(k));
const goTo = vi.fn();
const EMAIL = "owner@corp.test";

vi.mock("@/lib/api", async () => {
  const real = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return {
    ApiError: real.ApiError, BASE_URL: "/api/v1", toApiError: real.toApiError,
    api: { get: vi.fn(), post: vi.fn(), patch: vi.fn(), put: vi.fn(), delete: vi.fn() },
  };
});
vi.mock("sonner", () => ({ toast: Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn() }) }));
const get = api.get as unknown as ReturnType<typeof vi.fn>;
const post = api.post as unknown as ReturnType<typeof vi.fn>;
const patch = api.patch as unknown as ReturnType<typeof vi.fn>;
const put = api.put as unknown as ReturnType<typeof vi.fn>;
const del = api.delete as unknown as ReturnType<typeof vi.fn>;

const KINDS = [
  { kind: "budget", label: "Limite du jour", description: "Les appels gratuits sont bientôt épuisés.", who: "L'administrateur." },
  { kind: "ingest.done", label: "Documents prêts", description: "Vos documents sont lus.", who: "La personne qui les a ajoutés." },
];
const PREFS: Preferences = { notify: { "ingest.done": false }, ui: { ...UI_DEFAULTS }, kinds: KINDS };

const WS = {
  id: 2, name: "Contracts", description: "Vendor contracts", system_prompt: "Répondez en français.", chat_model: null, kg_language: null, kg_entity_types: null,
  document_count: 3, indexed_count: 3, created_at: "", updated_at: "", role: "owner",
};
const MEMBERS = [
  { user_id: 1, email: "owner@corp.test", name: "Olive", role: "owner", created_at: "" },
  { user_id: 5, email: "bob@corp.test", name: "", role: "viewer", created_at: "" },
];
const USAGE = {
  since: "2026-12-01T00:00:00Z", requests: 1342, calls_today: 41, calls_limit: 50, questions: 120, answers: 118,
  by_model: [
    { model: "google/gemma-4-31b-it:free", billing: "local", requests: 1300, input_tokens: 0, output_tokens: 0 },
    { model: "unknown", billing: "local", requests: 42, input_tokens: 0, output_tokens: 0 },
  ],
  by_kind: { ingest: { requests: 42 }, chat: { requests: 1300 } },
};
const MODELS = { ready: true, models: [
  { id: "google/gemma-4-31b-it:free", label: "Gemma 4 31B", failed_seconds: null },
  { id: "x/slow:free", label: "Slow", failed_seconds: 300 },
] };

function serve(over: Record<string, unknown> = {}) {
  const routes: Record<string, unknown> = {
    "/me/preferences": PREFS, "/workspaces": [WS], "/workspaces/2": WS, "/workspaces/2/members": MEMBERS,
    "/me/usage": USAGE, "/models": MODELS, "/auth/tokens": [
      { id: 3, name: "laptop", prefix: "nxr_ab12", created_at: "2026-12-01T00:00:00", expires_at: null, last_used_at: null, revoked: false },
      { id: 4, name: "old", prefix: "nxr_zz", created_at: "2026-11-01T00:00:00", expires_at: null, last_used_at: null, revoked: true },
    ],
    ...over,
  };
  get.mockImplementation(async (path: string) => {
    if (path in routes) return routes[path];
    throw new ApiError(`no route ${path}`, 404);
  });
}

function Where() {
  const l = useLocation();
  return <div data-testid="where">{l.pathname + l.search}</div>;
}
function Loader() {
  useLoadPreferences();
  return null;
}

function wrap(s = "account", ui = <SettingsPage ws={2} />) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[`/w/2/settings?s=${s}`]}>
        <Loader />
        <div className="v2">{ui}</div>
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const signIn = (over: object = {}) =>
  useAuthStore.setState({ user: { id: 1, email: EMAIL, name: "Olive", is_admin: true, auth_provider: "local", ...over } });

beforeEach(() => {
  usePrefs.setState({ loaded: false, ui: { ...UI_DEFAULTS }, notify: {}, kinds: [] });
  signIn();
  serve();
  localStorage.clear();
  vi.stubGlobal("location", { ...window.location, assign: goTo });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("sections", () => {
  it("picks the section from ?s= and falls back to Account", () => {
    expect(sectionOf("usage")).toBe("usage");
    expect(sectionOf("bogus")).toBe("account");
    expect(sectionOf(null)).toBe("account");
  });
  it("switches sections through the URL and names the workspace", async () => {
    wrap("account");
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("Compte");
    expect(await screen.findByRole("button", { name: /Contracts/ })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Notifications" }));
    expect(screen.getByTestId("where").textContent).toBe("/w/2/settings?s=notifications");
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("Notifications");
  });
});

describe("account", () => {
  it("saves the name", async () => {
    patch.mockResolvedValue({ id: 1, email: "owner@corp.test", name: "Olive Q" });
    wrap("account");
    const name = screen.getByRole("textbox", { name: "Nom" });
    const save = screen.getByRole("button", { name: "Enregistrer" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    await userEvent.clear(name);
    await userEvent.type(name, "Olive Q");
    await userEvent.click(save);
    expect(patch).toHaveBeenCalledWith("/me/profile", { name: "Olive Q" });
    await waitFor(() => expect(useAuthStore.getState().user?.name).toBe("Olive Q"));
  });

  it("checks the new password before sending and signs out after the change", async () => {
    post.mockResolvedValue(undefined);
    wrap("account");
    const btn = screen.getByRole("button", { name: "Changer le mot de passe" }) as HTMLButtonElement;
    await userEvent.type(screen.getByLabelText("Mot de passe actuel"), "old-pass-1");
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe"), "short");
    expect(screen.getByText("Au moins 8 caractères.")).toBeTruthy();
    await userEvent.clear(screen.getByLabelText("Nouveau mot de passe"));
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe"), "New-Passw0rd!");
    expect(btn.disabled).toBe(true); // not repeated yet
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe, encore"), "New-Passw0rd?");
    expect(screen.getByText("Les deux nouveaux mots de passe sont différents.")).toBeTruthy();
    expect(btn.disabled).toBe(true);
    await userEvent.clear(screen.getByLabelText("Nouveau mot de passe, encore"));
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe, encore"), "New-Passw0rd!");
    expect(btn.disabled).toBe(false);
    await userEvent.click(btn);
    expect(post).toHaveBeenCalledWith("/auth/password", { current_password: "old-pass-1", new_password: "New-Passw0rd!" });
    await waitFor(() => expect(goTo).toHaveBeenCalledWith("/login"));
  });

  it("a wrong current password keeps the session", async () => {
    post.mockRejectedValue(new ApiError("Mot de passe actuel incorrect", 403));
    wrap("account");
    await userEvent.type(screen.getByLabelText("Mot de passe actuel"), "nope");
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe"), "New-Passw0rd!");
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe, encore"), "New-Passw0rd!");
    await userEvent.click(screen.getByRole("button", { name: "Changer le mot de passe" }));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("Mot de passe actuel incorrect"));
    expect(goTo).not.toHaveBeenCalled();
  });

  it("lists live tokens, creates one shown once, revokes after confirming", async () => {
    post.mockResolvedValue({ id: 9, name: "ci", prefix: "nxr_cd", created_at: "", expires_at: null, last_used_at: null, revoked: false, token: "nxr_secret_value" });
    del.mockResolvedValue(undefined);
    wrap("account");
    const list = await screen.findByRole("list", { name: "Vos jetons" });
    expect(within(list).getByText("laptop")).toBeTruthy();
    expect(within(list).queryByText("old")).toBeNull();
    await userEvent.type(screen.getByLabelText("Nom du jeton"), "ci");
    await userEvent.selectOptions(screen.getByLabelText("Durée du jeton"), "0");
    await userEvent.click(screen.getByRole("button", { name: "Créer" }));
    expect(post).toHaveBeenCalledWith("/auth/tokens", { name: "ci", expires_days: null });
    expect(await screen.findByText("nxr_secret_value")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Révoquer laptop" }));
    expect(del).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Révoquer" }));
    expect(del).toHaveBeenCalledWith("/auth/tokens/3");
  });

  it("signs out everywhere after confirming", async () => {
    post.mockResolvedValue(undefined);
    wrap("account");
    await userEvent.click(screen.getByRole("button", { name: "Se déconnecter partout" }));
    expect(post).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Se déconnecter partout" }));
    expect(post).toHaveBeenCalledWith("/auth/logout?everywhere=true");
    await waitFor(() => expect(goTo).toHaveBeenCalledWith("/login"));
  });

  it("signs out here through the server, then opens the login page", async () => {
    post.mockResolvedValue(undefined);
    wrap("account");
    await userEvent.click(screen.getByRole("button", { name: "Se déconnecter" }));
    expect(post).toHaveBeenCalledWith("/auth/logout");
    await waitFor(() => expect(goTo).toHaveBeenCalledWith("/login"));
  });

  it("a session already closed goes to the login page; another failure stays here", async () => {
    post.mockRejectedValueOnce(new ApiError("Le serveur ne répond pas", 503)).mockRejectedValueOnce(new ApiError("Non connecté", 401));
    wrap("account");
    await userEvent.click(screen.getByRole("button", { name: "Se déconnecter" }));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("Le serveur ne répond pas"));
    expect(goTo).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Se déconnecter" }));
    await waitFor(() => expect(goTo).toHaveBeenCalledWith("/login"));
  });

  it("a Google account has no password here", () => {
    signIn({ auth_provider: "google" });
    wrap("account");
    expect(screen.getByText(/Vous vous connectez avec Google/)).toBeTruthy();
    expect(screen.queryByLabelText("Mot de passe actuel")).toBeNull();
  });

  it("credits NexusRAG", () => {
    wrap("account");
    const link = screen.getByRole("link", { name: "NexusRAG" });
    expect(link.getAttribute("href")).toBe("https://github.com/LeDat98/NexusRAG");
    expect(link.parentElement!.textContent).toBe("Interface adaptée de NexusRAG, © 2026 Le Duc Dat, licence MIT");
  });

  it("asks a visitor to sign in", () => {
    useAuthStore.setState({ user: null });
    wrap("account");
    expect(screen.getByRole("link", { name: "Se connecter" }).getAttribute("href")).toBe("/login");
    expect(screen.queryByLabelText("Mot de passe actuel")).toBeNull();
    expect(get).not.toHaveBeenCalledWith("/auth/tokens");
    expect(get).not.toHaveBeenCalledWith("/me/preferences");
  });
});

describe("appearance and behaviour", () => {
  it("shows the server's values and saves a toggle", async () => {
    patch.mockImplementation(async (_p: string, body: { ui: object }) => ({ ...PREFS, ui: { ...PREFS.ui, ...body.ui } }));
    wrap("appearance");
    await waitFor(() => expect(usePrefs.getState().loaded).toBe(true));
    const sw = screen.getByRole("switch", { name: "Détails sous chaque réponse" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    await userEvent.click(sw);
    expect(patch).toHaveBeenCalledWith("/me/preferences", { ui: { usage_line: false } });
    await waitFor(() => expect(screen.getByRole("switch", { name: "Détails sous chaque réponse" }).getAttribute("aria-checked")).toBe("false"));
    expect(usePrefs.getState().ui.usage_line).toBe(false);
  });

  it("turns the live reasoning off and on", async () => {
    patch.mockImplementation(async (_p: string, body: { ui: object }) => ({ ...PREFS, ui: { ...PREFS.ui, ...body.ui } }));
    wrap("appearance");
    await waitFor(() => expect(usePrefs.getState().loaded).toBe(true));
    const sw = screen.getByRole("switch", { name: "Montrer les étapes pendant la réponse" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    await userEvent.click(sw);
    expect(patch).toHaveBeenCalledWith("/me/preferences", { ui: { reasoning: false } });
    await waitFor(() => expect(usePrefs.getState().ui.reasoning).toBe(false));
  });

  it("goes back when the server refuses", async () => {
    let release!: (e: Error) => void;
    patch.mockImplementation(() => new Promise((_r, rej) => (release = rej)));
    wrap("appearance");
    await waitFor(() => expect(usePrefs.getState().loaded).toBe(true));
    await userEvent.click(screen.getByRole("switch", { name: "Questions proposées" }));
    // moves at once
    expect(screen.getByRole("switch", { name: "Questions proposées" }).getAttribute("aria-checked")).toBe("false");
    await act(async () => release(new ApiError("nope", 422)));
    await waitFor(() => expect(screen.getByRole("switch", { name: "Questions proposées" }).getAttribute("aria-checked")).toBe("true"));
    expect(toast.error).toHaveBeenCalledWith("nope");
  });

  it("sets the answer mode for a new chat", async () => {
    patch.mockImplementation(async (_p: string, body: { ui: object }) => ({ ...PREFS, ui: { ...PREFS.ui, ...body.ui } }));
    wrap("appearance");
    await waitFor(() => expect(usePrefs.getState().loaded).toBe(true));
    const group = screen.getByRole("radiogroup", { name: "Mode de réponse d'une nouvelle conversation" });
    const thorough = within(group).getByRole("radio", { name: /Approfondi/ });
    expect(thorough.getAttribute("aria-checked")).toBe("true");
    // the dot is drawn by CSS (.radio.on i::after) alone: a second one in the markup doubled it
    for (const r of within(group).getAllByRole("radio")) expect(r.querySelector("i")!.childElementCount).toBe(0);
    expect(thorough.className).toContain("on");
    await userEvent.click(within(group).getByRole("radio", { name: /Recherche/ }));
    expect(patch).toHaveBeenCalledWith("/me/preferences", { ui: { default_mode: "Research" } });
  });

  it("the theme stays on this device", async () => {
    useThemeStore.getState().setTheme("light");
    wrap("appearance");
    await userEvent.click(screen.getByRole("radio", { name: "Sombre" }));
    expect(useThemeStore.getState().theme).toBe("dark");
    expect(patch).not.toHaveBeenCalled();
  });
});

describe("notifications", () => {
  it("lists each kind with who gets it, and turns one on", async () => {
    patch.mockImplementation(async (_p: string, body: { notify: object }) => ({ ...PREFS, notify: { ...PREFS.notify, ...body.notify } }));
    wrap("notifications");
    expect(await screen.findByText("Qui la reçoit : La personne qui les a ajoutés.")).toBeTruthy();
    expect(screen.getByRole("switch", { name: "Limite du jour" }).getAttribute("aria-checked")).toBe("true");
    const docs = screen.getByRole("switch", { name: "Documents prêts" });
    expect(docs.getAttribute("aria-checked")).toBe("false");
    await userEvent.click(docs);
    expect(patch).toHaveBeenCalledWith("/me/preferences", { notify: { "ingest.done": true } });
  });
});

describe("usage and limits", () => {
  it("shows today's calls out of the limit, the month, models and kinds of work, never a price", async () => {
    const { container } = wrap("usage");
    expect((await screen.findByTestId("today")).textContent).toBe("41 sur 50");
    expect(screen.getByTestId("month").textContent).toMatch(/^1\s342$/);
    expect(screen.getByText("Questions posées").nextSibling!.textContent).toBe("120");
    expect(screen.getByText("Réponses reçues").nextSibling!.textContent).toBe("118");
    expect(screen.getByRole("progressbar", { name: "Limite du jour utilisée" }).getAttribute("aria-valuenow")).toBe("82");
    expect(screen.getByText("La limite est presque atteinte.")).toBeTruthy();
    const models = screen.getByRole("table", { name: "Utilisation par modèle" });
    expect(within(models).getByText("gemma-4-31b-it")).toBeTruthy();
    expect(within(models).getByText("Non précisé")).toBeTruthy();
    expect(within(models).queryByText(/Jetons/)).toBeNull(); // pas mesurés : pas de colonne de zéros
    const rows = within(screen.getByRole("table", { name: "Utilisation par type de travail" })).getAllByRole("row").slice(1).map((r) => r.textContent);
    expect(rows[0]).toContain("Réponses");
    expect(rows[1]).toContain("Lecture des documents");
    expect(container.textContent).not.toContain("$");
  });

  it("shows the tokens when the server measured them", async () => {
    serve({ "/me/usage": { ...USAGE, by_model: [{ model: "a/b", requests: 1, input_tokens: 12_400, output_tokens: 820 }] } });
    wrap("usage");
    expect(await screen.findByText("12,4 k / 820")).toBeTruthy();
  });

  it("a server that counts neither today nor questions shows only what it knows", async () => {
    serve({ "/me/usage": { since: USAGE.since, requests: 0, by_model: [], by_kind: {} } });
    wrap("usage");
    expect(await screen.findByText("Rien ce mois-ci.")).toBeTruthy();
    expect(screen.queryByTestId("today")).toBeNull();
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.queryByText("Questions posées")).toBeNull();
  });

  it("says when the limit is reached, and stays at 100 %", async () => {
    serve({ "/me/usage": { ...USAGE, calls_today: 53 } });
    wrap("usage");
    expect(await screen.findByText(/Limite atteinte/)).toBeTruthy();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("100");
  });

  it("a closed session shows a message, not a crash", async () => {
    get.mockRejectedValue(new ApiError("Non connecté", 401));
    wrap("usage");
    expect(await screen.findByText("Votre utilisation n'a pas pu être chargée.")).toBeTruthy();
  });
});

describe("workspace", () => {
  it("an owner saves name, instructions and model in one go", async () => {
    put.mockResolvedValue(WS);
    wrap("workspace");
    const name = await screen.findByLabelText("Nom de l'espace");
    const save = screen.getByRole("button", { name: "Enregistrer" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    await userEvent.clear(name);
    await userEvent.type(name, "Contracts 2027");
    await userEvent.type(screen.getByLabelText("Consignes de l'espace"), " Soyez bref.");
    const model = screen.getByLabelText("Modèle de l'espace");
    await within(model).findByRole("option", { name: "Gemma 4 31B" });
    expect(within(model).getByRole("option", { name: "Slow (échec il y a 5\u00a0min)" })).toBeTruthy();
    await userEvent.selectOptions(model, "google/gemma-4-31b-it:free");
    expect(screen.getByText("Modifications non enregistrées")).toBeTruthy();
    await userEvent.click(save);
    expect(put).toHaveBeenCalledWith("/workspaces/2", {
      name: "Contracts 2027", description: "Vendor contracts", system_prompt: "Répondez en français. Soyez bref.", chat_model: "google/gemma-4-31b-it:free",
    });
  });

  it("keeps a model that is no longer offered, and says when none is ready", async () => {
    serve({ "/workspaces/2": { ...WS, chat_model: "old/gone:free" }, "/models": { ready: false, models: [] } });
    wrap("workspace");
    const model = (await screen.findByLabelText("Modèle de l'espace")) as HTMLSelectElement;
    expect(model.selectedOptions[0].textContent).toBe("gone");
    expect(await screen.findByText(/Aucun modèle n'est prêt/)).toBeTruthy();
  });

  it("deletes a workspace after confirming, then goes home", async () => {
    del.mockResolvedValue(undefined);
    wrap("workspace");
    await userEvent.click(await screen.findByRole("button", { name: "Supprimer l'espace" }));
    expect(del).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Supprimer" }));
    expect(del).toHaveBeenCalledWith("/workspaces/2");
    await waitFor(() => expect(screen.getByTestId("where").textContent).toBe("/"));
  });

  it("the common workspace cannot be deleted", async () => {
    serve({ "/workspaces/1": { ...WS, id: 1 }, "/workspaces/1/members": MEMBERS });
    wrap("workspace", <SettingsPage ws={1} />);
    expect(await screen.findByText(/Espace commun/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Supprimer l'espace" })).toBeNull();
  });

  it("manages members", async () => {
    post.mockResolvedValue(MEMBERS);
    patch.mockResolvedValue(MEMBERS);
    del.mockResolvedValue(undefined);
    wrap("workspace");
    const list = await screen.findByRole("list", { name: "Membres" });
    expect(within(list).getByText("(vous)")).toBeTruthy();
    await userEvent.selectOptions(within(list).getByLabelText("Rôle de bob@corp.test"), "editor");
    expect(patch).toHaveBeenCalledWith("/workspaces/2/members/5", { role: "editor" });
    const add = screen.getByRole("button", { name: "Ajouter" }) as HTMLButtonElement;
    expect(add.disabled).toBe(true);
    await userEvent.type(screen.getByLabelText("Adresse e-mail à ajouter"), "carol@corp.test");
    await userEvent.selectOptions(screen.getByLabelText("Rôle du nouveau membre"), "editor");
    await userEvent.click(add);
    expect(post).toHaveBeenCalledWith("/workspaces/2/members", { email: "carol@corp.test", role: "editor" });
    await waitFor(() => expect((screen.getByLabelText("Adresse e-mail à ajouter") as HTMLInputElement).value).toBe(""));
    await userEvent.click(within(list).getByRole("button", { name: "Retirer bob@corp.test" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Retirer" }));
    expect(del).toHaveBeenCalledWith("/workspaces/2/members/5");
  });

  it("a failed member change says why", async () => {
    post.mockRejectedValue(new ApiError("Déjà membre\u00a0: changez plutôt son rôle", 409));
    wrap("workspace");
    await screen.findByRole("list", { name: "Membres" });
    await userEvent.type(screen.getByLabelText("Adresse e-mail à ajouter"), "bob@corp.test");
    await userEvent.click(screen.getByRole("button", { name: "Ajouter" }));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("Déjà membre\u00a0: changez plutôt son rôle"));
    expect((screen.getByLabelText("Adresse e-mail à ajouter") as HTMLInputElement).value).toBe("bob@corp.test");
  });

  it("a viewer sees the settings but cannot change them", async () => {
    serve({ "/workspaces/2": { ...WS, role: "viewer" } });
    wrap("workspace");
    expect(await screen.findByText(/ses propriétaires en changent les paramètres/)).toBeTruthy();
    expect((screen.getByLabelText("Nom de l'espace") as HTMLInputElement).disabled).toBe(true);
    expect(screen.queryByLabelText("Modèle de l'espace")).toBeNull();
    expect(screen.queryByRole("button", { name: "Enregistrer" })).toBeNull();
    expect(screen.queryByRole("list", { name: "Membres" })).toBeNull();
    expect(get).not.toHaveBeenCalledWith("/workspaces/2/members");
  });

  it("an editor changes name and description, not the model", async () => {
    put.mockResolvedValue(WS);
    serve({ "/workspaces/2": { ...WS, role: "editor" } });
    wrap("workspace");
    const desc = await screen.findByLabelText("Description de l'espace");
    await userEvent.type(desc, " 2027");
    expect(screen.queryByLabelText("Modèle de l'espace")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Enregistrer" }));
    expect(put).toHaveBeenCalledWith("/workspaces/2", { name: "Contracts", description: "Vendor contracts 2027", system_prompt: "Répondez en français." });
  });

  it("a workspace that cannot be read shows a message", async () => {
    get.mockRejectedValue(new ApiError("Non connecté", 401));
    wrap("workspace");
    expect(await screen.findByText("Cet espace n'a pas pu être chargé.")).toBeTruthy();
  });
});

// ---------------------------------------------------------------------------
// The preferences take effect
// ---------------------------------------------------------------------------

describe("preferences in the chat", () => {
  const msg = (over: Partial<V2Message> = {}): V2Message => ({
    key: "m1", role: "assistant", content: "Answer", usage: { model: "a/gemma:free", input_tokens: 1200, output_tokens: 80, billing: "local" },
    ...over,
  } as V2Message);

  it("the usage line follows usage_line", () => {
    const { container, rerender } = render(<UsageLine msg={msg()} />);
    expect(container.querySelector(".usage")).not.toBeNull();
    act(() => usePrefs.setState({ ui: { ...UI_DEFAULTS, usage_line: false } }));
    rerender(<UsageLine msg={msg()} />);
    expect(container.querySelector(".usage")).toBeNull();
  });

  it("a new chat starts in the preferred mode and remembers it; an open chat keeps the last mode", () => {
    let mode = "";
    function Probe({ start }: { start?: "Quick" | "Thorough" | "Research" }) {
      mode = useMode(start)[0];
      return null;
    }
    lastMode("Quick");
    render(<Probe />);
    expect(mode).toBe("Quick");
    cleanup();
    render(<Probe start="Research" />);
    expect(mode).toBe("Research");
    expect(savedMode()).toContain("Research");
  });

  it("a preference that arrives after the first display still applies, unless a mode was chosen", () => {
    let mode = "";
    let choose: (m: "Quick" | "Thorough" | "Research") => void = () => {};
    function Probe({ start }: { start?: "Quick" | "Thorough" | "Research" }) {
      [mode, choose] = useMode(start);
      return null;
    }
    lastMode("Thorough");
    const first = render(<Probe />);
    first.rerender(<Probe start="Quick" />);
    expect(mode).toBe("Quick");
    cleanup();
    const second = render(<Probe />);
    act(() => choose("Research"));
    second.rerender(<Probe start="Quick" />);
    expect(mode).toBe("Research");
  });

  it("the big composer uses the preference once loaded", () => {
    get.mockResolvedValue({ skills: [] });
    usePrefs.setState({ loaded: true, ui: { ...UI_DEFAULTS, default_mode: "Quick" } });
    lastMode("Research");
    const qc = new QueryClient();
    render(
      <QueryClientProvider client={qc}>
        <MemoryRouter><div className="v2"><Composer ws={2} big placeholder="Ask" running={false} onSend={vi.fn()} onStop={vi.fn()} /></div></MemoryRouter>
      </QueryClientProvider>,
    );
    expect(screen.getByRole("button", { name: /Answer mode|Mode de réponse/ }).textContent).toMatch(/Quick|Rapide/);
    expect(savedMode()).toContain("Quick");
  });

  it("the small composer keeps the last mode", () => {
    get.mockResolvedValue({ skills: [] });
    usePrefs.setState({ loaded: true, ui: { ...UI_DEFAULTS, default_mode: "Quick" } });
    lastMode("Research");
    const qc = new QueryClient();
    render(
      <QueryClientProvider client={qc}>
        <MemoryRouter><div className="v2"><Composer ws={2} placeholder="Ask" running={false} onSend={vi.fn()} onStop={vi.fn()} /></div></MemoryRouter>
      </QueryClientProvider>,
    );
    expect(screen.getByRole("button", { name: /Answer mode|Mode de réponse/ }).textContent).toMatch(/Research|Recherche/);
  });
});
