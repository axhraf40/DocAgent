/**
 * Comparaison : une question, deux réponses côte à côte. À gauche l'agent
 * multimodal, qui lit l'image des pages ; à droite une recherche classique sur
 * le texte seul. Les sources s'ouvrent dans le même volet que les conversations.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";
import { FileText, Images, Send, Square } from "lucide-react";
import { Answer } from "./Answer";
import { DocumentPicker, ModelMenu } from "./ChoiceButtons";
import { useChoices, useChosenDocuments } from "./choices";
import { SIDES, applyEvent, emptySide, runCompare, type Side } from "./compareStream";
import { useThread } from "./ctx";
import { qk, usable, useDocuments } from "./data";
import { messageOf } from "./text";
import { HealthNotice } from "./Visitor";
import { Ic } from "./ui";
import type { V2Message } from "./types";

const HEAD: Record<Side, { title: string; text: string; icon: typeof Images }> = {
  multimodal: { title: "Agent multimodal", text: "Lit l'image des pages, tableaux et figures compris", icon: Images },
  texte: { title: "Texte seul", text: "Cherche dans le texte extrait du PDF", icon: FileText },
};

export function ComparePage({ ws }: { ws: number }) {
  const qc = useQueryClient();
  const docs = useDocuments(ws);
  const chosen = useChosenDocuments(ws);
  const setThread = useThread((s) => s.set);
  const [text, setText] = useState("");
  const [asked, setAsked] = useState("");
  const [sides, setSides] = useState<Record<Side, V2Message> | null>(null);
  const [chat, setChat] = useState<number | null>(null);
  const [error, setError] = useState("");
  const abort = useRef<AbortController | null>(null);
  const running = !!sides && SIDES.some((s) => sides[s].streaming);
  const ready = (docs.data ?? []).filter(usable);

  // le volet et l'aperçu cherchent les sources dans ces deux messages
  const messages = useMemo(() => (sides ? SIDES.map((s) => sides[s]) : []), [sides]);
  useEffect(() => setThread({ messages }), [messages, setThread]);
  useEffect(() => () => (abort.current?.abort(), setThread({ messages: [] })), [setThread]);

  const start = async () => {
    const question = text.trim();
    if (!question || running || !ready.length) return;
    const control = new AbortController();
    abort.current = control;
    const now = Date.now();
    setAsked(question);
    setError("");
    setChat(null);
    setSides({ multimodal: emptySide(`cmp-${now}-m`, now), texte: emptySide(`cmp-${now}-t`, now) });
    /** Un côté encore ouvert à la fin du flux est clos, avec la raison s'il est vide. */
    const close = (reason?: string) =>
      setSides((all) => {
        if (!all) return all;
        const end = (m: V2Message) => (m.streaming ? { ...m, streaming: false, elapsedMs: Date.now() - now, error: m.content ? undefined : reason } : m);
        return { multimodal: end(all.multimodal), texte: end(all.texte) };
      });
    try {
      const id = await runCompare({
        ws,
        question,
        documentIds: chosen.filter((d) => ready.some((x) => x.id === d)),
        model: useChoices.getState().model,
        signal: control.signal,
        onSide: (side, event) => setSides((all) => (all?.[side] ? { ...all, [side]: applyEvent(all[side], event, Date.now()) } : all)),
      });
      close("La réponse est vide.");
      setChat(id);
      void qc.invalidateQueries({ queryKey: qk.chats(ws) });
    } catch (e) {
      const stopped = (e as Error).name === "AbortError";
      close(stopped ? "Stopped" : "La réponse a été interrompue.");
      if (!stopped) setError(messageOf(e, "La comparaison a échoué."));
      // ce qui était déjà écrit devient une conversation, le temps que le serveur voie l'arrêt
      else setTimeout(() => void qc.invalidateQueries({ queryKey: qk.chats(ws) }), 800);
    }
  };

  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col cmpc">
          <h1 className="ph1">Comparaison</h1>
          <p className="t2" style={{ margin: "4px 0 20px" }}>Une même question, deux façons de lire vos documents.</p>
          <div className="composer" style={{ maxWidth: "none", margin: 0 }}>
            <textarea
              rows={2}
              style={{ height: 52 }}
              aria-label="Question à comparer"
              placeholder={docs.isSuccess && !ready.length ? "Ajoutez un document pour poser une question" : "Une question dont la réponse est dans un tableau ou une figure…"}
              value={text}
              maxLength={4000}
              onChange={(e) => setText(e.target.value)}
              onKeyDown={(e) => {
                if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
                e.preventDefault();
                void start();
              }}
            />
            <div className="cbar">
              <ModelMenu />
              <DocumentPicker ws={ws} />
              <span className="grow" />
              {running ? (
                <button className="btn sec" onClick={() => abort.current?.abort()}><Ic icon={Square} />Arrêter</button>
              ) : (
                <button className="btn pri" onClick={start} disabled={!text.trim() || !ready.length}><Ic icon={Send} />Comparer</button>
              )}
            </div>
          </div>
          <HealthNotice />
          {error && <div className="notice err" role="alert" style={{ marginTop: 16 }}>{error}</div>}
          {sides && (
            <section className="thread cmp" aria-label={`Réponses à : ${asked}`}>
              <h2 className="cmpq">{asked}</h2>
              <div className="cmpg">
                {SIDES.map((s) => (
                  <div key={s} className="card cmpside">
                    <div className="cmph">
                      <Ic icon={HEAD[s].icon} className="t2" />
                      <div>
                        <h3>{HEAD[s].title}</h3>
                        <p className="cap">{HEAD[s].text}</p>
                      </div>
                    </div>
                    <Answer msg={sides[s]} />
                    <SourceList msg={sides[s]} />
                  </div>
                ))}
              </div>
              {chat && <p className="sm t2" style={{ marginTop: 16 }}>Cette comparaison est gardée dans <Link className="lnk" to={`/w/${ws}/c/${chat}`}>vos conversations</Link>.</p>}
            </section>
          )}
        </div>
      </div>
    </main>
  );
}

/** Les pages trouvées par ce côté, citées ou non. */
function SourceList({ msg }: { msg: V2Message }) {
  const docs = useThread((s) => s.docs);
  if (msg.streaming || !msg.sources.length) return null;
  // plusieurs passages d'une même page : une seule entrée
  const pages = msg.sources.filter((s, i, all) => all.findIndex((x) => x.document_id === s.document_id && x.page_no === s.page_no) === i);
  return (
    <div className="cmps">
      <div className="secl">Pages consultées</div>
      {pages.map((s) => (
        <button key={String(s.index)} className="chip" data-ref={`s:${msg.key}/${s.index}`} aria-haspopup="dialog">
          <Ic icon={FileText} />
          <span className="ell">{docs.get(s.document_id)?.display_name ?? s.title ?? "Document"}</span>
          {s.page_no > 0 && <span className="t3">p. {s.page_no}</span>}
        </button>
      ))}
    </div>
  );
}
