import { useEffect, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { api, streamChat } from "../api";
import type { AgentEvent, Citation, Message } from "../types";

const SUGGESTIONS = [
  "Résume ce document en 5 points clés.",
  "Quels sont les chiffres principaux mentionnés ?",
  "Que montrent les figures et les tableaux ?",
];

// Turn "[3]" into a markdown link that we render as a citation badge.
const linkCitations = (text: string) => text.replace(/\[(\d{1,2})\](?!\()/g, "[$1](#cite-$1)");

function StepView({ e }: { e: AgentEvent }) {
  switch (e.type) {
    case "plan":
      return <li>🧭 <b>Plan</b> : {e.reasoning || "—"}{e.queries.length > 0 && <> → {e.queries.map((q) => <code key={q}>{q}</code>)}</>}</li>;
    case "search":
      return <li>🔎 <b>Recherche</b> <code>{e.query}</code> : {e.hits} résultats, {e.new} nouveaux</li>;
    case "reflect":
      return <li>🤔 <b>Vérification</b> : {e.sufficient ? "contexte suffisant" : `manque : ${e.missing}`}{e.new_queries.map((q) => <code key={q}>{q}</code>)}</li>;
    default:
      return null;
  }
}

function CitationCard({ c }: { c: Citation }) {
  const icon = c.modality === "image" ? "🖼️" : c.modality === "scan" ? "📷" : "📄";
  return (
    <a id={`src-${c.n}`} className="citation" href={api.fileUrl(c.doc_id, c.page)} target="_blank" rel="noreferrer" title={c.snippet}>
      <span className="cite-n">{c.n}</span>
      <span>{icon} {c.doc_name} · p.{c.page}</span>
    </a>
  );
}

function AssistantMessage({ m }: { m: Message }) {
  const [open, setOpen] = useState(false);
  const steps = (m.steps ?? []).filter((s) => ["plan", "search", "reflect"].includes(s.type));
  const byN = new Map((m.citations ?? []).map((c) => [c.n, c]));
  return (
    <div className="msg assistant">
      {steps.length > 0 && (
        <div className="steps">
          <button className="link" onClick={() => setOpen(!open)}>
            {m.pending && !m.content ? "L'agent travaille…" : `Raisonnement de l'agent (${steps.length} étapes)`} {open ? "▴" : "▾"}
          </button>
          {(open || (m.pending && !m.content)) && <ul>{steps.map((s, i) => <StepView key={i} e={s} />)}</ul>}
        </div>
      )}
      {m.pending && !m.content && steps.length === 0 && <div className="typing"><span /><span /><span /></div>}
      {m.content && (
        <div className="markdown">
          <ReactMarkdown
            remarkPlugins={[remarkGfm]}
            components={{
              a: ({ href, children }) => {
                const match = href?.match(/^#cite-(\d+)$/);
                if (match) {
                  const c = byN.get(Number(match[1]));
                  return c ? (
                    <a className="cite-inline" href={api.fileUrl(c.doc_id, c.page)} target="_blank" rel="noreferrer" title={`${c.doc_name}, p.${c.page}\n${c.snippet}`}>{match[1]}</a>
                  ) : <sup>[{match[1]}]</sup>;
                }
                return <a href={href} target="_blank" rel="noreferrer">{children}</a>;
              },
            }}
          >
            {linkCitations(m.content)}
          </ReactMarkdown>
        </div>
      )}
      {m.error && <div className="error-text small">⚠️ {m.error}</div>}
      {!m.pending && m.citations && m.citations.length > 0 && (
        <div className="citations">{m.citations.map((c) => <CitationCard key={c.n} c={c} />)}</div>
      )}
    </div>
  );
}

export default function Chat({ docIds, hasDocs }: { docIds: string[] | null; hasDocs: boolean }) {
  const [messages, setMessages] = useState<Message[]>([]);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const abort = useRef<AbortController | null>(null);
  const bottom = useRef<HTMLDivElement>(null);

  useEffect(() => {
    bottom.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages]);

  const update = (fn: (m: Message) => Message) =>
    setMessages((all) => [...all.slice(0, -1), fn(all[all.length - 1])]);

  async function send(question: string) {
    if (!question.trim() || busy) return;
    const history = messages.filter((m) => m.content).map(({ role, content }) => ({ role, content }));
    setMessages((all) => [...all, { role: "user", content: question }, { role: "assistant", content: "", steps: [], pending: true }]);
    setInput("");
    setBusy(true);
    abort.current = new AbortController();
    try {
      await streamChat({ question, history, doc_ids: docIds }, (e) => {
        if (e.type === "token") update((m) => ({ ...m, content: m.content + e.text }));
        else if (e.type === "citations") update((m) => ({ ...m, citations: e.citations }));
        else if (e.type === "error") update((m) => ({ ...m, error: e.message }));
        else if (e.type !== "done") update((m) => ({ ...m, steps: [...(m.steps ?? []), e] }));
      }, abort.current.signal);
    } catch (err) {
      if ((err as Error).name !== "AbortError") update((m) => ({ ...m, error: (err as Error).message }));
    } finally {
      update((m) => ({ ...m, pending: false }));
      setBusy(false);
    }
  }

  return (
    <div className="chat">
      <div className="messages">
        {messages.length === 0 && (
          <div className="empty">
            <h1>Interrogez vos documents</h1>
            <p className="muted">
              {hasDocs ? "L'agent planifie ses recherches, lit le texte, les tableaux et les figures, puis répond en citant ses sources."
                : "Commencez par déposer un document dans le panneau de gauche."}
            </p>
            {hasDocs && <div className="suggestions">{SUGGESTIONS.map((s) => <button key={s} onClick={() => send(s)}>{s}</button>)}</div>}
          </div>
        )}
        {messages.map((m, i) => m.role === "user"
          ? <div key={i} className="msg user">{m.content}</div>
          : <AssistantMessage key={i} m={m} />)}
        <div ref={bottom} />
      </div>
      <form className="composer" onSubmit={(e) => { e.preventDefault(); send(input); }}>
        <textarea
          value={input}
          placeholder={docIds ? `Question sur ${docIds.length} document(s) sélectionné(s)…` : "Posez une question sur vos documents…"}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); send(input); } }}
          rows={1}
        />
        {busy
          ? <button type="button" onClick={() => abort.current?.abort()}>Stop</button>
          : <button type="submit" disabled={!input.trim()}>Envoyer</button>}
      </form>
    </div>
  );
}
