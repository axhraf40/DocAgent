// @vitest-environment jsdom
/** Images et liens d'un outil connecté : pendant la réponse, puis relus dans la conversation enregistrée. */
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import type { ToolCall } from "@/types";
import { Answer } from "./Answer";
import { CallDetails } from "./Activity";
import { toV2Message } from "./data";
import { addCall } from "./stream";
import { imageAlt } from "./ToolImages";
import type { V2Message } from "./types";

afterEach(cleanup);

const URL1 = "/api/v1/workspaces/1/mcp/calls/5/images/1";
const call = (over: Partial<ToolCall> = {}): ToolCall => ({
  id: "mcp-5", name: "canva__generate-image", kind: "outside", label: "canva · generate-image", args: { prompt: "un cœur" }, ok: true, ms: 9000,
  summary: "1 image reçue", result: "{}", sources: [], images: [{ url: URL1, type: "image/png", size: 70 }],
  links: [{ url: "https://www.canva.com/M/abc", host: "www.canva.com" }], ...over,
});
const blank: V2Message = { key: "a1", role: "assistant", content: "Voici.", sources: [], images: [], provenance: null, steps: [] };
const show = (m: V2Message) => render(<MemoryRouter><Answer msg={m} /></MemoryRouter>);

describe("images d'un outil", () => {
  it("shows the image under the answer, with its download and its Canva link", () => {
    show(addCall({ ...blank, streaming: true }, call(), 0));
    expect(screen.getByRole("img", { name: "Image créée par canva · generate-image : un cœur" }).getAttribute("src")).toBe(URL1);
    expect(screen.getByRole("link", { name: "Télécharger l'image" }).hasAttribute("download")).toBe(true);
    const link = screen.getByRole("link", { name: "Ouvrir www.canva.com" });
    expect([link.getAttribute("href"), link.getAttribute("rel")]).toEqual(["https://www.canva.com/M/abc", "noopener noreferrer"]);
  });

  it("keeps the image when the saved conversation is read again", () => {
    const steps = JSON.parse(JSON.stringify([{ step: "tool", detail: "Appel", at: 1, call: call() }]));
    show(toV2Message({ message_id: "m1", role: "assistant", content: "Voici.", agent_steps: steps } as Parameters<typeof toV2Message>[0]));
    expect(screen.getByRole("img").getAttribute("src")).toBe(URL1);
  });

  it("names another site by its domain and ignores a link that is not https", async () => {
    render(<CallDetails call={call({ images: undefined, links: [{ url: "https://faux-canva.com/x", host: "faux-canva.com" }, { url: "javascript:alert(1)", host: "canva.com" }] })} />);
    await userEvent.click(screen.getByRole("button", { name: "Détails" }));
    expect(screen.getAllByRole("link").map((a) => a.textContent)).toEqual(["Ouvrir faux-canva.com"]);
  });

  it("says when the image is gone", () => {
    show(addCall(blank, call(), 0));
    fireEvent.error(screen.getByRole("img"));
    expect(screen.getByText("Cette image n'est plus disponible.")).toBeTruthy();
  });

  it("describes an image without a prompt by its tool", () => {
    expect(imageAlt(call({ args: {} }))).toBe("Image créée par canva · generate-image");
  });
});
