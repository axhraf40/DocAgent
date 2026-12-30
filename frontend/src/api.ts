import type { AgentEvent, DocumentInfo, Health } from "./types";

async function json<T>(r: Response): Promise<T> {
  if (!r.ok) {
    const body = await r.json().catch(() => ({}));
    throw new Error(body.detail ?? `HTTP ${r.status}`);
  }
  return r.json();
}

export const api = {
  health: () => fetch("/api/health").then((r) => json<Health>(r)),
  listDocuments: () => fetch("/api/documents").then((r) => json<DocumentInfo[]>(r)),
  upload: (file: File) => {
    const form = new FormData();
    form.append("file", file);
    return fetch("/api/documents", { method: "POST", body: form }).then((r) => json<DocumentInfo>(r));
  },
  remove: (id: string) => fetch(`/api/documents/${id}`, { method: "DELETE" }).then((r) => json(r)),
  fileUrl: (id: string, page?: number) => `/api/documents/${id}/file${page ? `#page=${page}` : ""}`,
};

/** POST /api/chat and read the Server-Sent Events stream. */
export async function streamChat(
  body: { question: string; history: { role: string; content: string }[]; doc_ids: string[] | null },
  onEvent: (e: AgentEvent) => void,
  signal?: AbortSignal,
) {
  const r = await fetch("/api/chat", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
    signal,
  });
  if (!r.ok || !r.body) throw new Error(`HTTP ${r.status}`);
  const reader = r.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    const parts = buffer.split("\n\n");
    buffer = parts.pop() ?? "";
    for (const part of parts) {
      const line = part.trim();
      if (line.startsWith("data: ")) onEvent(JSON.parse(line.slice(6)));
    }
  }
}
