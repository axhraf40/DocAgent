/** Comparaison : ce que devient chaque côté au fil des événements. */
import { describe, expect, it } from "vitest";
import { applyEvent, emptySide, readEvents, type AgentEvent } from "./compareStream";

const play = (events: AgentEvent[]) => events.reduce((m, e, i) => applyEvent(m, e, 1000 + i * 100), emptySide("a", 1000));

describe("applyEvent", () => {
  it("écrit les étapes, les sources, puis la réponse", () => {
    const m = play([
      { type: "plan", data: { queries: ["dose adulte"] } },
      { type: "search", data: { query: "dose adulte", pages: 6 } },
      { type: "sources", data: { sources: [{ index: "S001", document_id: 4 }, { index: 2, document_id: 5 }] } },
      { type: "token", data: { text: "1 g " } },
      { type: "token", data: { text: "[S001]" } },
      { type: "verify", data: { ok: true } },
      { type: "done", data: { seconds: 7.5 } },
    ]);
    expect(m.steps.map((s) => s.step)).toEqual(["analyzing", "retrieving", "tool"]);
    expect(m.steps[1].detail).toBe("dose adulte · 6 pages");
    expect(m.sources.map((s) => s.index)).toEqual(["S001", "S2"]);
    expect(m.content).toBe("1 g [S001]");
    expect(m).toMatchObject({ streaming: false, elapsedMs: 7500 });
  });

  it("efface la réponse quand elle est réécrite, et garde ce qui est écrit en cas d'erreur", () => {
    expect(play([{ type: "token", data: { text: "faux" } }, { type: "revise", data: {} }]).content).toBe("");
    expect(play([{ type: "token", data: { text: "début" } }, { type: "error", data: { message: "Modèle occupé" } }]))
      .toMatchObject({ content: "début", error: "Modèle occupé", streaming: false });
  });
});

describe("readEvents", () => {
  it("recolle un événement coupé entre deux morceaux, même au milieu d'une lettre", async () => {
    const bytes = new TextEncoder().encode('event: side\ndata: {"side":"texte","type":"token","data":{"text":"é"}}\n\nevent: complete\ndata: {"chat_id":7}\n\n');
    const cut = bytes.indexOf(0xc3) + 1;
    const res = new Response(new ReadableStream({
      start(c) {
        c.enqueue(bytes.slice(0, cut));
        c.enqueue(bytes.slice(cut));
        c.close();
      },
    }));
    const seen = [];
    for await (const e of readEvents(res)) seen.push(e);
    expect(seen).toEqual([
      { event: "side", data: { side: "texte", type: "token", data: { text: "é" } } },
      { event: "complete", data: { chat_id: 7 } },
    ]);
  });
});
