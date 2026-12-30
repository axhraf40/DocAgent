// @vitest-environment jsdom
/** Visiteur sans compte : questions restantes, liens de compte, refus du serveur. */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { toApiError } from "@/lib/api";
import { accountUrl, useAuthStore, type AuthUser } from "@/stores/authStore";
import { MembersOnly, NoQuestionsLeft, QuestionsLeft } from "./Visitor";

const person = (guest: boolean) => ({ id: 1, email: "", name: "", is_admin: false, auth_provider: guest ? "guest" : "local", guest, guest_left: guest ? 2 : null }) as AuthUser;
const refusal = (detail: unknown) => new Response(JSON.stringify({ detail }), { status: 401 });
const assign = vi.fn();

beforeEach(() => {
  assign.mockReset();
  vi.stubGlobal("location", { pathname: "/w/1/c/4", search: "?src=t:a", hash: "", assign, set href(u: string) { assign(u); } });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useAuthStore.getState().setUser(null as never);
});

describe("les liens de compte", () => {
  it("ramènent à la page d'où l'on vient", () => {
    expect(new URL(accountUrl("login"), "http://x").searchParams.get("next")).toBe("/w/1/c/4?src=t:a");
    render(<><MembersOnly title="Questions" text="Avec un compte…" /><QuestionsLeft left={1} /></>);
    expect(screen.getByRole("heading", { name: "Questions" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Créer un compte" }).getAttribute("href")).toBe(accountUrl("signup"));
    expect(document.body.textContent).toContain("encore 1 question.");
  });

  it("remplacent la zone de question quand il n'en reste plus", () => {
    render(<NoQuestionsLeft />);
    expect(screen.getByRole("status").textContent).toContain("vos 3 questions");
    expect(screen.getAllByRole("link")).toHaveLength(2);
  });
});

describe("un refus 401", () => {
  it("mène à la connexion pour une action réservée, ou une session expirée", async () => {
    useAuthStore.getState().setUser(person(true));
    await toApiError(refusal("Connectez-vous."), undefined, true);
    expect(assign).toHaveBeenLastCalledWith(accountUrl("login"));
    useAuthStore.getState().setUser(person(false));
    await toApiError(refusal("Session expirée."));
    expect(assign).toHaveBeenCalledTimes(2);
  });

  it("reste sur la page pour une lecture de visiteur ou la limite de questions", async () => {
    useAuthStore.getState().setUser(person(true));
    expect((await toApiError(refusal("Réservé aux comptes."))).message).toBe("Réservé aux comptes.");
    const limit = await toApiError(refusal({ code: "guest_limit", message: "Vos 3 questions sont posées." }), undefined, true);
    expect(limit).toMatchObject({ message: "Vos 3 questions sont posées.", status: 401 });
    expect(assign).not.toHaveBeenCalled();
  });
});
