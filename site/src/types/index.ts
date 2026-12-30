// Formats échangés avec le serveur.

export interface KnowledgeBase {
  id: number;
  name: string;
  description: string | null;
  system_prompt: string | null;
  kg_language: string | null;
  kg_entity_types: string[] | null;
  document_count: number;
  indexed_count: number;
  created_at: string;
  updated_at: string;
  // Multi-user mode: the caller's role and owner-visible settings
  role?: WorkspaceRole | null;
  chat_provider?: string | null;
  chat_model?: string | null;
  has_api_key?: boolean;
  monthly_budget_usd?: number | null;
  redact_pii_at_index?: boolean;
  retention_days?: number | null;
  allow_web_search?: boolean;
  allow_code_execution?: boolean;
  web_allowed_domains?: string[] | null;
}

export type WorkspaceRole = "viewer" | "editor" | "owner";

export interface WorkspaceMember {
  user_id: number;
  email: string;
  name: string;
  role: WorkspaceRole;
  created_at: string;
}

export type DocumentAccess = "workspace" | "restricted";

export type DocumentStatus = "pending" | "parsing" | "indexing" | "processing" | "indexed" | "failed";

export interface Document {
  id: number;
  workspace_id: number;
  filename: string;
  original_filename: string;
  file_type: string;
  file_size: number;
  status: DocumentStatus;
  chunk_count: number;
  error_message: string | null;
  created_at: string;
  updated_at: string;
  page_count?: number;
  image_count?: number;
  table_count?: number;
  parser_version?: string;
  processing_time_ms?: number;
  access?: DocumentAccess;
  uploaded_by?: number | null;
}

export interface ChatImageRef {
  ref_id?: string;  // 4-char alphanumeric ID, e.g. "p4f2"
  image_id: string;
  document_id: number;
  page_no: number;
  caption: string;
  url: string;
  width: number;
  height: number;
}

export interface ChatSourceChunk {
  index: number | string;  // number for legacy, string for new [a3x9] format
  chunk_id: string;
  content: string;
  document_id: number;
  page_no: number;
  heading_path: string[];
  score: number;
  source_type?: "vector" | "kg" | "section" | "file" | "web" | "data" | "tool";
  url?: string | null;
  title?: string | null;
}

export type ResearchTaskKind = "documents" | "web" | "data";

export type ResearchTaskStatus = "pending" | "running" | "done" | "failed" | "stopped";

/** Image rendue par un outil connecté, gardée et servie par le site. */
export interface ToolImage {
  url: string;
  type: string;
  size: number;
}

/** Lien https rendu par un outil : le site ne l'ouvre jamais lui-même. */
export interface ToolLink {
  url: string;
  host: string;
}

/** One finished tool call (backend app/services/activity.py call_record, 08 §13).
 * args and result are redacted and clipped by the server; result is plain text. */
export interface ToolCall {
  id: string;
  name: string;
  kind: string; // search, list, read, calculate, skill, files, web, code, outside, tool
  label?: string;
  args: Record<string, unknown>;
  ok: boolean;
  ms: number;
  summary: string;
  result: string;
  sources: string[];
  /** Outside (MCP) tools: how the call was allowed */
  approval?: "auto" | "approved" | "declined" | "expired" | "blocked";
  /** Images et liens rendus par un outil connecté */
  images?: ToolImage[];
  links?: ToolLink[];
  /** Deep Research: the worker that made the call */
  task?: string;
}

export interface ResearchTask {
  id: string;
  question: string;
  kind: ResearchTaskKind;
  document_ids: number[];
  rationale: string;
  status: ResearchTaskStatus;
  detail: string;
  source_count: number;
  error: string | null;
  ms: number;
  cost_usd?: number | null;
  // Activity (08 §13), live while the worker runs
  model?: string;
  /** ms into the run when the latest attempt started */
  started_at?: number | null;
  attempts?: number;
  input_tokens?: number;
  output_tokens?: number;
  step_count?: number;
  /** the worker's tool calls (live from tool_call events; saved with the report) */
  steps?: ToolCall[];
}

export interface ResearchUsage {
  model?: string;
  input_tokens?: number;
  output_tokens?: number;
  estimated_cost_usd?: number | null;
  web_search_requests?: number;
}

export type ResearchDepth = "quick" | "standard" | "deep";

export interface ResearchInfo {
  objective: string;
  outline: string[];
  tasks: ResearchTask[];
  orchestrator_model: string;
  worker_model: string;
  depth?: ResearchDepth;
  web_search?: boolean;
  code_execution?: boolean;
  charts?: number;
  sources_found?: number;
  sources_cited?: number;
  duration_ms?: number;
  cost_breakdown?: Record<string, ResearchUsage>;
  /** time and cost of planning */
  plan_ms?: number;
  plan_cost_usd?: number | null;
}

/** A Deep Research run (backend app/services/research_runs.py Run.public). */
export interface ResearchRun {
  id: string;
  workspace_id: number;
  chat_id: number | null;
  question: string;
  status: "running" | "done" | "failed" | "stopped";
  phase: string;
  background: boolean;
  /** epoch ms */
  started_at: number;
  finished: boolean;
}
