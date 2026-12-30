export type DocStatus = "processing" | "ready" | "error";

export interface DocumentInfo {
  id: string;
  name: string;
  status: DocStatus;
  pages: number;
  chunks: number;
  error: string | null;
}

export interface Citation {
  n: number;
  chunk_id: string;
  doc_id: string;
  doc_name: string;
  page: number;
  modality: "text" | "image" | "scan";
  snippet: string;
}

export type AgentEvent =
  | { type: "plan"; reasoning: string; queries: string[] }
  | { type: "search"; step: number; query: string; hits: number; new: number }
  | { type: "reflect"; step: number; sufficient: boolean; missing: string; new_queries: string[] }
  | { type: "citations"; citations: Citation[] }
  | { type: "token"; text: string }
  | { type: "error"; message: string }
  | { type: "done" };

export interface Message {
  role: "user" | "assistant";
  content: string;
  steps?: AgentEvent[];
  citations?: Citation[];
  error?: string;
  pending?: boolean;
}

export interface Health {
  api_key_set: boolean;
  chat_model: string;
  vision_model: string | null;
  embeddings: string | null;
}
