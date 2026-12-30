import { useRef, useState } from "react";
import { api } from "../api";
import type { DocumentInfo, Health } from "../types";

interface Props {
  docs: DocumentInfo[];
  selected: Set<string>;
  setSelected: (s: Set<string>) => void;
  refresh: () => void;
  health: Health | null;
}

const ACCEPT = ".pdf,.txt,.md,.png,.jpg,.jpeg,.webp";

export default function Sidebar({ docs, selected, setSelected, refresh, health }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function upload(files: FileList | null) {
    if (!files) return;
    setError(null);
    for (const f of Array.from(files)) {
      try {
        await api.upload(f);
      } catch (e) {
        setError(`${f.name}: ${(e as Error).message}`);
      }
    }
    refresh();
  }

  function toggle(id: string) {
    const next = new Set(selected);
    next.has(id) ? next.delete(id) : next.add(id);
    setSelected(next);
  }

  async function remove(id: string) {
    await api.remove(id);
    const next = new Set(selected);
    next.delete(id);
    setSelected(next);
    refresh();
  }

  return (
    <aside className="sidebar">
      <div className="brand">
        <span className="logo">◆</span>
        <div>
          <div className="brand-name">DocAgent</div>
          <div className="brand-sub">RAG agentique multimodal</div>
        </div>
      </div>

      <div
        className={`dropzone ${dragging ? "dragging" : ""}`}
        onClick={() => input.current?.click()}
        onDragOver={(e) => { e.preventDefault(); setDragging(true); }}
        onDragLeave={() => setDragging(false)}
        onDrop={(e) => { e.preventDefault(); setDragging(false); upload(e.dataTransfer.files); }}
      >
        <strong>Déposer des documents</strong>
        <span>PDF, images, texte</span>
        <input ref={input} type="file" multiple accept={ACCEPT} hidden onChange={(e) => { upload(e.target.files); e.target.value = ""; }} />
      </div>
      {error && <div className="small error-text">{error}</div>}

      <div className="section-title">
        Documents {selected.size > 0 && <button className="link" onClick={() => setSelected(new Set())}>tout inclure</button>}
      </div>
      <ul className="doclist">
        {docs.length === 0 && <li className="muted small">Aucun document pour l'instant.</li>}
        {docs.map((d) => (
          <li key={d.id} className={`doc ${selected.has(d.id) ? "selected" : ""}`}>
            <label title="Limiter la recherche à ce document">
              <input type="checkbox" checked={selected.has(d.id)} disabled={d.status !== "ready"} onChange={() => toggle(d.id)} />
              <a href={api.fileUrl(d.id)} target="_blank" rel="noreferrer" className="doc-name">{d.name}</a>
            </label>
            <div className="doc-meta">
              {d.status === "processing" && <span className="pill processing">analyse…</span>}
              {d.status === "ready" && <span className="pill ready">{d.pages} p · {d.chunks} extraits</span>}
              {d.status === "error" && <span className="pill err" title={d.error ?? ""}>erreur</span>}
              <button className="icon" title="Supprimer" onClick={() => remove(d.id)}>✕</button>
            </div>
          </li>
        ))}
      </ul>

      {health && (
        <div className="models small muted">
          <div>LLM : {health.chat_model}</div>
          <div>Vision : {health.vision_model ?? "désactivée"}</div>
          <div>Embeddings : {health.embeddings ?? "BM25 seulement"}</div>
        </div>
      )}
    </aside>
  );
}
