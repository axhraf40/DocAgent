/** Accueil, conversation et documents. */
import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle, BookPlus, CheckCircle2, ChevronDown, FileText, Loader2, Lock, MessageSquare, MoreHorizontal,
  Pencil, Search, Sparkles, Upload,
} from "lucide-react";
import { toast } from "sonner";
import { accountUrl, useAuthStore, useGuest } from "@/stores/authStore";
import { BudgetBanner, useBudgetBanner } from "./Budget";
import { ContextMeterButton } from "./ContextMeter";
import { useUi } from "./prefs";
import { latestContext } from "./context";
import { Answer } from "./Answer";
import { UserText } from "./UserText";
import { plainText } from "./markdown";
import { useChoices, useChosenDocuments } from "./choices";
import { ACCEPT, Composer, currentMode, useSendFiles } from "./Composer";
import { useDocumentActions } from "./DocActions";
import { useThread } from "./ctx";
import {
  useAddCorpus, useChats, useDocuments, useFollowups, useHistory, usePromptLibrary, useRenameChat, useStarters, useWorkspaceList, usable,
} from "./data";
import { StatusCell, pagesRead } from "./Pane";
import { Followups, SkillOffer, Starters } from "./Suggest";
import { LibraryStrip, SaveToggle } from "./Prompts";
import { draftFromChat } from "./Skills";
import { completionList } from "./library";
import { followRun, newKey, sendTurn, stopTurn, useStream } from "./stream";
import { count, fold, messageOf } from "./text";
import { NoQuestionsLeft, HealthNotice, QuestionsLeft, useQuestionsLeft } from "./Visitor";
import { ConfirmDialog, Ic, MenuButton, PromptDialog, when } from "./ui";
import type { Mode, V2Message } from "./types";

const HINT_KEY = "docagent_source_opens";
/** H7: the hint shows until the user has opened a source three times. */
export function countOpen() {
  try {
    localStorage.setItem(HINT_KEY, String(Number(localStorage.getItem(HINT_KEY) || 0) + 1));
  } catch {
    /* storage unavailable */
  }
}
const hintSeen = () => Number(localStorage.getItem(HINT_KEY) || 0) >= 3;

function greeting(): string {
  const h = new Date().getHours();
  return h >= 5 && h < 18 ? "Bonjour" : "Bonsoir";
}

// ---------------------------------------------------------------------------
// Home
// ---------------------------------------------------------------------------
function RecentChats({ ws, name }: { ws: number; name: string }) {
  const chats = useChats(ws);
  return (
    <>
      {(chats.data ?? []).slice(0, 3).map((c) => (
        <Link key={c.id} className="lrow" to={`/w/${ws}/c/${c.id}`}>
          <Ic icon={MessageSquare} className="t2" />
          <span style={{ flex: 1, minWidth: 0 }}>
            <span className="tt" style={{ display: "block", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{c.title}</span>
            <span className="cap">{name}</span>
          </span>
          <span className="cap">{when(c.updated_at)}</span>
        </Link>
      ))}
    </>
  );
}

export function HomePage() {
  const user = useAuthStore((s) => s.user);
  const wsList = useWorkspaceList();
  const first = user?.guest ? "" : (user?.name || "").split(/\s+/)[0];
  const list = wsList.data ?? [];
  const left = useQuestionsLeft();
  return (
    <main className="main">
      <div className="scroll">
        <div className="col homec">
          <h1 className="hero left">{greeting()}{first ? `, ${first}` : ""}</h1>
          <p className="t2" style={{ fontSize: 16, lineHeight: "26px", margin: "4px 0 16px" }}>Posez une question sur les documents d'un espace. La réponse montre la page d'où vient chaque information.</p>
          {list.length > 0 && (
            <div className="row" style={{ marginBottom: 32, flexWrap: "wrap" }}>
              <Link className="btn lg pri" to={`/w/${list[0].id}`}><Ic icon={MessageSquare} />Poser une question</Link>
              {left !== null && <span className="sm t2"><QuestionsLeft left={left} /></span>}
            </div>
          )}
          {list.length > 0 && (
            <section className="recent">
              <h2 style={{ fontSize: 16, fontWeight: 600, marginBottom: 8 }}>Reprendre</h2>
              <div className="card" style={{ marginBottom: 32 }}>
                {list.slice(0, 3).map((w) => <RecentChats key={w.id} ws={w.id} name={w.name} />)}
              </div>
            </section>
          )}
          <div className="row" style={{ marginBottom: 8 }}>
            <h2 style={{ fontSize: 16, fontWeight: 600 }}>Espaces</h2>
          </div>
          {wsList.isLoading && <div className="sk" style={{ height: 96 }} />}
          {!wsList.isLoading && list.length === 0 && (
            <div className="card empty">Aucun espace. Créez-en un depuis le menu pour ajouter des documents.</div>
          )}
          <div className="cards">
            {list.map((w) => (
              <Link key={w.id} className="card" to={`/w/${w.id}`} style={{ padding: 16, textAlign: "left" }}>
                <div style={{ fontWeight: 600, fontSize: 14 }}>{w.name}</div>
                <div className="sm t2" style={{ margin: "4px 0 16px" }}>{w.description || (w.document_count ? "" : "Aucun document")}</div>
                <div className="row">
                  {w.document_count > 0 ? (
                    <>
                      <span className="badge"><Ic icon={FileText} />{count(w.indexed_count, "document prêt", "documents prêts")}</span>
                      {w.document_count > w.indexed_count && (
                        <span className="badge warn"><Ic icon={Loader2} />{w.document_count - w.indexed_count} en lecture ou en échec</span>
                      )}
                    </>
                  ) : (
                    <span className="badge"><Ic icon={Upload} />Ajouter des documents</span>
                  )}
                </div>
              </Link>
            ))}
          </div>
        </div>
      </div>
    </main>
  );
}

// ---------------------------------------------------------------------------
// Chat (new and existing)
// ---------------------------------------------------------------------------
function Header({ title, ws, chatId }: { title?: string; ws: number; chatId: number | null }) {
  const rename = useRenameChat(ws);
  const nav = useNavigate();
  const guest = useGuest();
  const [dlg, setDlg] = useState(false);
  return (
    <header className="mh">
      {title && chatId && guest && <span className="title"><span>{title}</span></span>}
      {title && chatId && !guest && (
        <MenuButton className="title" label="Actions sur la conversation" width={260} items={[
          { label: "Renommer", icon: Pencil, onSelect: () => setDlg(true) },
          { label: "Créer une compétence", icon: Sparkles, desc: "Garde la façon de répondre demandée ici, pour la prochaine fois",
            onSelect: () => draftFromChat(ws, chatId, nav) },
        ]}>
          <span>{title}</span>
          <Ic icon={ChevronDown} className="t3" />
        </MenuButton>
      )}
      <span className="grow" />
      {dlg && chatId && (
        <PromptDialog
          title="Renommer la conversation"
          label="Nom"
          initial={title}
          action="Renommer"
          onClose={() => setDlg(false)}
          onSubmit={(t) => rename.mutateAsync({ id: chatId, title: t }).catch((e) => toast.error(messageOf(e, "La conversation n'a pas pu être renommée.")))}
        />
      )}
    </header>
  );
}

function EmptyWorkspace({ ws }: { ws: number }) {
  const guest = useGuest();
  const role = useWorkspaceList().data?.find((w) => w.id === ws)?.role;
  const { sendFiles, sending } = useSendFiles(ws);
  const input = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  if (guest) return <div className="card empty">Cet espace n'a pas encore de document. Connectez-vous pour en ajouter.</div>;
  if (role === "viewer") return <div className="card empty">Cet espace n'a pas encore de document. Seuls ses éditeurs et ses propriétaires peuvent en ajouter.</div>;
  return (
    <div
      className="drop"
      style={over ? { borderColor: "var(--accent)", background: "var(--accent-subtle)" } : undefined}
      onDragOver={(e) => (e.preventDefault(), setOver(true))}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => {
        e.preventDefault();
        setOver(false);
        sendFiles(Array.from(e.dataTransfer.files));
      }}
    >
      <Ic icon={Upload} big className="t2" />
      <div style={{ fontSize: 16, fontWeight: 500, margin: "12px 0 4px" }}>Déposez vos fichiers ici</div>
      <div className="sm t2" style={{ marginBottom: 16 }}>PDF, ou image PNG, JPEG ou WebP</div>
      <p className="sm t2" style={{ margin: "0 auto 16px", maxWidth: 460 }}>{PRIVACY}</p>
      <div className="row" style={{ justifyContent: "center", flexWrap: "wrap" }}>
        <button className="btn sec" onClick={() => input.current?.click()} disabled={sending}>
          <Ic icon={Upload} />Choisir des fichiers
        </button>
        <ExamplesButton ws={ws} />
      </div>
      <input ref={input} type="file" multiple hidden accept={ACCEPT} onChange={(e) => (sendFiles(Array.from(e.target.files ?? [])), (e.target.value = ""))} />
    </div>
  );
}

/** Chaque page ajoutée part vers un service externe (READING_MODELS ou VISION_MODELS). */
const PRIVACY = "Ajoutez seulement des documents publics, jamais un dossier de patient : chaque page est envoyée à un service externe, comme Google Gemini, pour être lue.";

/** Ajoute les recommandations publiques de la HAS fournies avec DocAgent. */
function ExamplesButton({ ws }: { ws: number }) {
  const add = useAddCorpus(ws);
  const [asking, setAsking] = useState(false);
  const start = () =>
    add.mutate(undefined, {
      onSuccess: (r) => toast.success(r.added ? `${count(r.added, "document ajouté", "documents ajoutés")}.` : "Les exemples sont déjà dans cet espace."),
      onError: (e) => toast.error(messageOf(e, "Les exemples n'ont pas pu être ajoutés.")),
    });
  return (
    <>
    <button
      className="btn sec"
      disabled={add.isPending}
      title="Des recommandations publiques de la Haute Autorité de santé"
      onClick={() => setAsking(true)}
    >
      <Ic icon={add.isPending ? Loader2 : BookPlus} className={add.isPending ? "spin" : ""} />
      Exemples de la HAS
    </button>
    {asking && (
      <ConfirmDialog
        title="Ajouter les exemples de la HAS&nbsp;?"
        body="Leur lecture par le modèle peut utiliser les réponses gratuites du jour. Elle s'arrête à la limite et vous pourrez la reprendre le lendemain."
        action="Ajouter"
        danger={false}
        onClose={() => setAsking(false)}
        onConfirm={start}
      />
    )}
    </>
  );
}

export function ChatPage({ ws, chatId }: { ws: number; chatId: number | null }) {
  const nav = useNavigate();
  const guest = useGuest();
  const qc = useQueryClient();
  const hist = useHistory(ws, chatId);
  const docs = useDocuments(ws);
  const wsList = useWorkspaceList();
  const liveKey = chatId ? String(chatId) : newKey(ws);
  const live = useStream((s) => s.live[liveKey]);
  const elapsed = useStream((s) => s.elapsed);
  const setThread = useThread((s) => s.set);
  const scroller = useRef<HTMLDivElement>(null);
  const [showHint] = useState(() => !hintSeen());

  const messages: V2Message[] = useMemo(() => {
    let persisted = (chatId ? hist.data?.messages : []) ?? [];
    persisted = persisted.map((m) => (elapsed[m.key] ? { ...m, elapsedMs: elapsed[m.key] } : m));
    if (!live) return persisted;
    if (persisted.some((m) => m.key === live.answer.key)) return persisted; // saved copy is back
    const last = persisted[persisted.length - 1];
    if (last?.role === "user" && last.content === live.user.content) persisted = persisted.slice(0, -1);
    return [...persisted, live.user, live.answer];
  }, [chatId, hist.data, live, elapsed]);

  useEffect(() => setThread({ messages }), [messages, setThread]);

  // A research run of this chat still going (started on a page that went
  // away, or running in the background): follow it here (08 §13 C3).
  const histReady = !!hist.data;
  const checked = useRef<number | null>(null);
  useEffect(() => {
    if (guest || !chatId || !histReady || checked.current === chatId) return; // une recherche demande un compte
    checked.current = chatId;
    void followRun(ws, chatId, qc);
  }, [guest, chatId, histReady, ws, qc]);

  // follow the answer while it streams, unless the user scrolled up
  const pinned = useRef(true);
  useEffect(() => {
    const el = scroller.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [messages]);
  useEffect(() => {
    pinned.current = true;
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [chatId]);

  const running = !!live?.answer.streaming;
  const ready = (docs.data ?? []).filter(usable);
  const notReady = (docs.data ?? []).filter((d) => !usable(d));
  const wsName = wsList.data?.find((w) => w.id === ws)?.name ?? "cet espace";
  const noDocs = docs.isSuccess && (docs.data ?? []).length === 0;
  const chosen = useChosenDocuments(ws);
  const left = useQuestionsLeft();

  // entre l'envoi et le changement d'adresse, la page d'accueil ne doit pas revenir : elle remettrait le mode par défaut
  const [sent, setSent] = useState(false);
  const send = (text: string, mode: Mode) => {
    pinned.current = true;
    setSent(true);
    sendTurn({
      ws,
      chatId,
      message: text,
      mode,
      model: useChoices.getState().model,
      documentIds: chosen.filter((id) => ready.some((d) => d.id === id)),
      history: messages.filter((m) => !m.error).map((m) => ({ role: m.role, content: m.content })),
      qc,
      onChat: (c) => {
        if (!chatId) nav(`/w/${ws}/c/${c.id}`, { replace: true });
      },
    });
  };
  const retry = (i: number) => {
    const q = [...messages.slice(0, i)].reverse().find((m) => m.role === "user");
    if (q) send(q.content, currentMode());
  };

  // Suggested questions (08 §F1): starters on a new chat, follow-ups for the latest answer
  const last = messages[messages.length - 1];
  const latest = last?.role === "assistant" ? last : undefined;
  // une réponse encore inconnue du serveur n'a pas de propositions
  const savedLatest = latest && hist.data?.messages.some((m) => m.key === latest.key) ? latest : undefined;
  const showFollowups = useUi("followups");
  const tabComplete = useUi("tab_complete");
  const skillOffers = useUi("skill_offers");
  const followups = useFollowups(ws, showFollowups ? savedLatest : undefined);
  const isNew = !chatId && !live;
  const docsVersion = ready.map((d) => `${d.id}:${d.updated_at}`).join(",");
  const starters = useStarters(ws, showFollowups && isNew && ready.length > 0, docsVersion);
  const library = usePromptLibrary(ws, !noDocs);
  const completions = useMemo(
    () =>
      running || !tabComplete
        ? []
        : completionList(((isNew ? starters.data : followups.data) ?? []).map((s) => s.text), library.data),
    [isNew, starters.data, followups.data, running, library.data, tabComplete],
  );

  const [banner, dismissBanner] = useBudgetBanner(ws);
  const paused = !!banner?.blocked;
  const composer = (big: boolean) => left === 0 && !running ? (
    <>
      <NoQuestionsLeft />
      <HealthNotice />
    </>
  ) : (
    <Composer
      ws={ws}
      big={big}
      autoFocus
      placeholder={
        noDocs ? "Ajoutez un document pour poser une question" : paused ? "Limite d'utilisation atteinte" : big ? "Posez une question sur vos documents…" : "Continuez la conversation…"
      }
      running={running}
      disabled={noDocs || paused}
      onSend={send}
      onStop={() => stopTurn(liveKey)}
      completions={completions}
      meter={big ? undefined : <ContextMeterButton ctx={latestContext(messages)} />}
      hint={
        left !== null ? (
          <QuestionsLeft left={left} />
        ) : !big && showHint && messages.some((m) => m.provenance?.traces.length) ? (
          <>
            Un nombre <span className="tn" style={{ background: "none" }}>souligné en pointillés</span> mène à sa source. Cliquez pour ouvrir la page.
          </>
        ) : undefined
      }
    />
  );

  if (!chatId && !live && sent) return <main className="main" />;
  if (!chatId && !live) {
    return (
      <main className="main">
        <Header ws={ws} chatId={null} />
        <div className="scroll">
          <div className="col heroc">
            {noDocs ? (
              <>
                <h1 className="hero">Ajoutez vos documents</h1>
                <p className="t2" style={{ fontSize: 16, lineHeight: "26px", textAlign: "center", margin: "8px 0 32px" }}>
                  Les réponses de cet espace viennent uniquement des documents que vous y ajoutez.
                </p>
                <EmptyWorkspace ws={ws} />
              </>
            ) : (
              <>
                <h1 className="hero">Que voulez-vous savoir ?</h1>
                <p className="t2" style={{ fontSize: 16, lineHeight: "26px", textAlign: "center", margin: "8px 0 0" }}>
                  {docs.isSuccess && ready.length === 0 ? "Aucun document n'est encore prêt dans" : <>Les réponses viennent {ready.length === 0 ? "des documents" : ready.length === 1 ? "du document prêt" : `des ${ready.length} documents prêts`} de</>}{" "}
                  <b style={{ fontWeight: 500, color: "var(--text-1)" }}>{wsName}</b>{docs.isSuccess && ready.length === 0 ? "." : ", avec la page source de chaque information."}
                </p>
              </>
            )}
          </div>
          {!noDocs && (
            <div className="col" style={{ padding: "32px 24px 48px" }}>
              <BudgetBanner banner={banner} onDismiss={dismissBanner} />
              {composer(true)}
              <div className="row sm t2" style={{ marginTop: 12, gap: 16, flexWrap: "wrap" }}>
                {ready.slice(0, 4).map((d) => (
                  <span key={d.id} className="row" style={{ gap: 4 }}><Ic icon={CheckCircle2} className="t3" />{d.display_name}</span>
                ))}
                {ready.length > 4 && <span className="t3">+{ready.length - 4} autres</span>}
                {notReady.length > 0 && (
                  <Link className="row" style={{ gap: 4, color: "var(--warning)", minHeight: 24 }} to={`/w/${ws}/documents`}>
                    <Ic icon={AlertTriangle} />
                    {notReady.length} en lecture ou en échec
                  </Link>
                )}
              </div>
              <Starters ws={ws} enabled={showFollowups && ready.length > 0} docsVersion={docsVersion} onPick={(t) => send(t, currentMode())} />
              <LibraryStrip ws={ws} onAsk={(t) => send(t, currentMode())} />
            </div>
          )}
        </div>
      </main>
    );
  }

  const title = hist.data?.chat?.title ?? (live ? plainText(live.user.content).slice(0, 60) : "");
  return (
    <main className="main">
      <Header ws={ws} chatId={chatId} title={title} />
      <div
        className="scroll"
        ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget;
          pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
        }}
      >
        <div className="thread">
          <div className="col">
            {hist.isLoading && chatId && !live && (
              <div>{[70, 90, 60].map((w, i) => <div key={i} className="sk" style={{ width: `${w}%` }} />)}</div>
            )}
            {hist.isError && <div className="notice err">Cette conversation est introuvable. Elle a peut-être été supprimée.</div>}
            {messages.map((m, i) =>
              m.role === "user" ? (
                <div key={m.key} className="mu">
                  {!m.error && m.content.trim() && <SaveToggle ws={ws} text={m.content} />}
                  <div className="bubble"><UserText text={m.content} /></div>
                </div>
              ) : (
                <Answer key={m.key} msg={m} onRetry={running ? undefined : () => retry(i)} />
              ),
            )}
            {savedLatest && !savedLatest.streaming && !savedLatest.error && (
              <>
                {skillOffers && <SkillOffer ws={ws} msg={savedLatest} disabled={running} />}
                {showFollowups && <Followups ws={ws} msg={savedLatest} onPick={(t) => send(t, currentMode())} disabled={running} />}
              </>
            )}
          </div>
        </div>
      </div>
      <div className="cwrap">
        <BudgetBanner banner={banner} onDismiss={dismissBanner} />
        {composer(false)}
      </div>
    </main>
  );
}

// ---------------------------------------------------------------------------
// Documents
// ---------------------------------------------------------------------------
export function DocumentsPage({ ws, selected, onSelect, onClose }: {
  ws: number;
  selected: number | null;
  onSelect: (id: number) => void;
  /** ferme le volet du document ouvert */
  onClose: () => void;
}) {
  const docs = useDocuments(ws);
  const guest = useGuest();
  const role = useWorkspaceList().data?.find((w) => w.id === ws)?.role;
  const canAdd = !guest && role !== "viewer";
  const { sendFiles, sending } = useSendFiles(ws);
  const actions = useDocumentActions(ws, (id) => id === selected && onClose());
  const input = useRef<HTMLInputElement>(null);
  const [q, setQ] = useState("");
  const all = docs.data ?? [];
  const list = all.filter((d) => fold(`${d.display_name} ${d.original_filename} ${d.publisher ?? ""}`).includes(fold(q)));
  const attention = all.filter((d) => d.status === "failed").length;

  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col">
          <div className="row" style={{ flexWrap: "wrap" }}>
            <h1 className="ph1">Documents</h1>
            <span className="grow" />
            {canAdd && all.length > 0 && (
              <>
                <ExamplesButton ws={ws} />
                <button className="btn pri" onClick={() => input.current?.click()} disabled={sending}>
                  <Ic icon={Upload} />Ajouter des documents
                </button>
                <input ref={input} type="file" multiple hidden accept={ACCEPT} onChange={(e) => (sendFiles(Array.from(e.target.files ?? [])), (e.target.value = ""))} />
              </>
            )}
          </div>
          <p className="t2" style={{ marginTop: 4 }}>
            Les réponses viennent uniquement des documents prêts.
            {guest && <> <a className="lnk" href={accountUrl("login")}>Connectez-vous</a> pour ajouter les vôtres.</>}
          </p>
          {canAdd && all.length > 0 && <p className="sm t2" style={{ marginTop: 4 }}>{PRIVACY}</p>}
          <div className="toolbar">
            <label className="search">
              <Ic icon={Search} />
              <input placeholder="Rechercher un document" aria-label="Rechercher un document" value={q} onChange={(e) => setQ(e.target.value)} />
            </label>
            <span className="grow" />
            <span className="cap">
              {count(all.length, "document")}
              {attention > 0 && ` · ${attention} à vérifier`}
            </span>
          </div>
          {docs.isLoading && <div className="sk" style={{ height: 120 }} />}
          {docs.isError && <div className="notice err">{messageOf(docs.error, "La liste n'a pas pu être chargée.")}</div>}
          {docs.isSuccess && all.length === 0 && <EmptyWorkspace ws={ws} />}
          {list.length > 0 && (
            <table className="dt docs">
              <thead>
                <tr><th>Nom</th><th className="c-state">État</th><th className="c-pages">Pages lues</th><th className="c-date">Ajouté</th><th style={{ width: 40 }} aria-label="Actions" /></tr>
              </thead>
              <tbody>
                {list.map((d) => (
                  <tr
                    key={d.id}
                    className={selected === d.id ? "on" : ""}
                    tabIndex={0}
                    onClick={() => onSelect(d.id)}
                    onKeyDown={(e) => e.key === "Enter" && e.target === e.currentTarget && onSelect(d.id)}
                  >
                    <td>
                      <div className="dname">
                        <span className="ic"><Ic icon={d.access === "restricted" ? Lock : FileText} /></span>
                        <span style={{ minWidth: 0 }}>
                          <span className="tt" style={{ display: "block" }}>{d.display_name}</span>
                          <span className="cap ell">{[d.publisher, d.date].filter(Boolean).join(", ") || d.original_filename}</span>
                        </span>
                      </div>
                    </td>
                    <td><StatusCell doc={d} /></td>
                    <td className="num t2 nw c-pages">{pagesRead(d) || "–"}</td>
                    <td className="t2 nw c-date">{when(d.created_at)}</td>
                    <td onClick={(e) => e.stopPropagation()}>
                      <MenuButton className="ib cp" label={`Actions pour ${d.display_name}`} align="right" width={260} items={actions.items(d)}>
                        <Ic icon={MoreHorizontal} />
                      </MenuButton>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {all.length > 0 && list.length === 0 && <div className="empty">Aucun document ne correspond à « {q} ».</div>}
        </div>
      </div>
      {actions.dialogs}
    </main>
  );
}
