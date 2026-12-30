/** Comparaison en direct : la même question à l'agent multimodal et au RAG sur le texte seul. */
import { send, toApiError } from "@/lib/api";
import type { ChatSourceChunk } from "@/types";
import { count } from "./text";
import type { StatusStep, V2Message } from "./types";

export type Side = "multimodal" | "texte";
export const SIDES: Side[] = ["multimodal", "texte"];

/** Un événement de l'agent, décrit dans docagent/schemas.py (AgentEvent). */
export interface AgentEvent {
  type: string;
  data: Record<string, unknown>;
}

export const emptySide = (key: string, startedAt: number): V2Message => ({
  key, role: "assistant", content: "", sources: [], images: [], provenance: null, steps: [], streaming: true, startedAt,
});

/** Les repères d'une réponse s'écrivent [S1] : une source numérotée 1 porte donc le nom S1. */
const named = (s: ChatSourceChunk): ChatSourceChunk => (/^\d+$/.test(String(s.index)) ? { ...s, index: `S${s.index}` } : s);

/** La réponse d'un côté après un événement de plus. */
export function applyEvent(m: V2Message, { type, data }: AgentEvent, now: number): V2Message {
  const at = now - (m.startedAt ?? now);
  const step = (step: string, detail: string): V2Message => ({ ...m, steps: [...m.steps, { step, detail, at } satisfies StatusStep] });
  switch (type) {
    case "plan":
      return step("analyzing", `Recherches prévues : ${(data.queries as string[] | undefined)?.join(" ; ") || "aucune"}`);
    case "search":
      return step("retrieving", `${data.query} · ${count(Number(data.pages) || 0, "page")}`);
    case "review":
      return step("tool", `${count(Number(data.kept) || 0, "page retenue", "pages retenues")}${data.missing ? ` · il manque : ${data.missing}` : ""}`);
    case "sources":
      return { ...m, sources: ((data.sources as ChatSourceChunk[]) ?? []).map(named) };
    case "token":
      return { ...m, content: m.content + String(data.text ?? "") };
    case "verify":
      if (data.ok == null) return step("tool", "Réponse non vérifiée : aucun autre modèle disponible");
      return step("tool", data.ok ? "Réponse conforme aux pages" : `À corriger : ${data.problem || "un point de la réponse"}`);
    case "revise":
      return { ...step("generating", "Rédaction de la version corrigée"), content: "" };
    case "error":
      return { ...m, streaming: false, error: String(data.message || "La réponse a été interrompue."), elapsedMs: at };
    case "done":
      return { ...m, streaming: false, elapsedMs: typeof data.seconds === "number" ? data.seconds * 1000 : at };
    default:
      return m;
  }
}

/** Lit un flux SSE et rend chaque événement avec ses données. */
export async function* readEvents(res: Response): AsyncGenerator<{ event: string; data: Record<string, unknown> }> {
  const reader = res.body?.getReader();
  if (!reader) throw new Error("La réponse est vide.");
  const decoder = new TextDecoder();
  let buffer = "";
  let event = "message";
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    buffer += decoder.decode(value, { stream: true });
    const lines = buffer.split("\n");
    buffer = lines.pop() ?? "";
    for (const line of lines) {
      if (line.startsWith("event:")) event = line.slice(6).trim();
      else if (line.startsWith("data:")) {
        try {
          yield { event, data: JSON.parse(line.slice(5)) };
        } catch {
          /* ligne incomplète : ignorée */
        }
      }
    }
  }
}

export interface CompareArgs {
  ws: number;
  question: string;
  documentIds: number[];
  model: string;
  signal: AbortSignal;
  onSide: (side: Side, event: AgentEvent) => void;
}

/** Lance la comparaison ; rend le numéro de la conversation où elle est gardée. */
export async function runCompare(a: CompareArgs): Promise<number | null> {
  const res = await send(`/compare/${a.ws}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ question: a.question, document_ids: a.documentIds, model: a.model }),
    signal: a.signal,
  });
  if (!res.ok) throw await toApiError(res, "La comparaison a échoué.", true);
  let chat: number | null = null;
  for await (const { event, data } of readEvents(res)) {
    if (event === "side") a.onSide(data.side as Side, { type: String(data.type), data: (data.data as Record<string, unknown>) ?? {} });
    else if (event === "complete") chat = Number(data.chat_id) || null;
    else if (event === "error") throw new Error(String(data.message || "La comparaison a échoué."));
  }
  return chat;
}
