/**
 * Context pane (02 §3, 03 §5.5): the Source tab shows what a number or chip
 * points at, the Document tab the whole document with the spot highlighted.
 * Which ref and tab are shown lives in the URL (?src=&tab=), see ctx.ts.
 */
import { useEffect, useMemo, useState } from "react";
import { AlertTriangle, CheckCircle2, ChevronDown, ChevronLeft, ChevronRight, Loader2, RotateCcw, X } from "lucide-react";
import { docOf, resolveRef, useThread, type Resolved } from "./ctx";
import { canResume, usable, useDocumentMarkdown, type V2DocumentInfo } from "./data";
import { useDocumentActions } from "./DocActions";
import { MarkedMarkdown, SourceTab, docName, locate } from "./Evidence";
import { PageView } from "./PageView";
import { Ic, LEVEL, MenuButton, useLayer, when } from "./ui";
import type { Evidence } from "./types";

/** Refs in the order they appear in the thread, for ‹ › (03 §5.5). */
export function refOrder(): string[] {
  const out: string[] = [];
  document.querySelectorAll<HTMLElement>(".v2 .thread [data-ref]").forEach((e) => {
    const r = e.dataset.ref!;
    if (!out.includes(r)) out.push(r);
  });
  return out;
}

function evidenceOf(r: Resolved): Evidence | undefined {
  if (!r || r.kind !== "trace") return undefined;
  if (r.trace.kind === "quote") return r.trace.evidence;
  return r.trace.calc.inputs.find((i) => i.evidence)?.evidence ?? r.trace.calc.check ?? undefined;
}

function fmtSize(n: number): string {
  if (n < 1024 * 1024) return `${Math.max(1, Math.round(n / 1024)).toLocaleString("fr-FR")} Ko`;
  return `${(n / 1024 / 1024).toLocaleString("fr-FR", { maximumFractionDigits: 1 })} Mo`;
}

export function statusText(status: string): { label: string; tone: "ok" | "run" | "err" } {
  if (status === "indexed") return { label: "Prêt", tone: "ok" };
  if (status === "failed") return { label: "Échec", tone: "err" };
  if (status === "pending") return { label: "En attente", tone: "run" };
  return { label: "Lecture en cours", tone: "run" };
}

export function StatusCell({ doc, full }: { doc: V2DocumentInfo; /** message entier, sans le couper */ full?: boolean }) {
  const s = doc.status !== "indexed" && usable(doc) ? { label: "Texte prêt, lecture en cours", tone: "run" as const } : statusText(doc.status);
  const error = doc.error_message;
  const partial = s.tone === "ok" && canResume(doc);
  if (s.tone === "run") return <span className="st t2"><Ic icon={Loader2} className="spin" />{s.label}</span>;
  if (s.tone === "ok" && !partial) return <span className="st ok"><Ic icon={CheckCircle2} />{s.label}</span>;
  return (
    <span className={`st ${partial ? "warn-text" : "err"}`} style={{ display: "block" }}>
      <span className="row" style={{ gap: 6 }}><Ic icon={AlertTriangle} />{partial ? "Lecture incomplète" : s.label}</span>
      {error && <span className={full ? "cap" : "cap ell"} style={{ display: "block", marginTop: 2 }} title={error}>{error}</span>}
    </span>
  );
}

/** « 12 sur 40 » : pages lues par le modèle de vision, sur les pages utiles. */
export function pagesRead(d: V2DocumentInfo): string {
  const useful = d.useful_pages ?? d.page_count ?? 0;
  return useful ? `${d.pages_read ?? 0} sur ${useful}` : "";
}

function DocDetails({ docId, onOpen, onClose }: { docId: number; onOpen: () => void; onClose: () => void }) {
  const d = useThread((s) => s.docs.get(docId));
  const ws = useThread((s) => s.ws);
  const actions = useDocumentActions(ws ?? 0, onClose);
  if (!d) return <p className="t2">Ce document n'est plus dans l'espace.</p>;
  return (
    <>
      <div className="row" style={{ marginBottom: 16 }}><StatusCell doc={d} full /></div>
      {d.note && <p className="notice sm" style={{ marginBottom: 16 }}>{d.note}</p>}
      <dl className="kv">
        <dt>Nom</dt><dd>{d.display_name}</dd>
        {d.title && d.title !== d.display_name && (<><dt>Titre</dt><dd>{d.title}</dd></>)}
        {d.publisher && (<><dt>Éditeur</dt><dd>{d.publisher}</dd></>)}
        {d.date && (<><dt>Date</dt><dd>{d.date}</dd></>)}
        {d.url && /^https?:/i.test(d.url) && (<><dt>Lien</dt><dd><a className="lnk" href={d.url} target="_blank" rel="noopener noreferrer" style={{ wordBreak: "break-all" }}>{d.url}</a></dd></>)}
        <dt>Fichier</dt><dd style={{ wordBreak: "break-all" }}>{d.original_filename}</dd>
        {d.file_size > 0 && (<><dt>Taille</dt><dd className="num">{fmtSize(d.file_size)}</dd></>)}
        {!!d.page_count && (<><dt>Pages</dt><dd className="num">{d.page_count}</dd></>)}
        {pagesRead(d) && (<><dt>Pages lues</dt><dd className="num">{pagesRead(d)}</dd></>)}
        {!!d.table_count && (<><dt>Tableaux</dt><dd className="num">{d.table_count}</dd></>)}
        {!!d.image_count && (<><dt>Figures</dt><dd className="num">{d.image_count}</dd></>)}
        {d.access === "restricted" && (<><dt>Accès</dt><dd>Restreint à son auteur et aux propriétaires de l'espace</dd></>)}
        <dt>Ajouté</dt><dd>{when(d.created_at)}</dd>
      </dl>
      <div className="row" style={{ marginTop: 32, flexWrap: "wrap" }}>
        <button className="btn sec" onClick={onOpen} disabled={!d.page_count}>Ouvrir le document</button>
        {actions.canRead(d) && <button className="btn sec" onClick={() => actions.read(d)}><Ic icon={RotateCcw} />Reprendre la lecture</button>}
        <MenuButton className="btn ghost" label="Autres actions" width={260} items={actions.items(d)}>
          Autres actions
          <Ic icon={ChevronDown} />
        </MenuButton>
      </div>
      {actions.dialogs}
    </>
  );
}

/** Le document entier : ses pages, ou tout le texte lu avec le passage cité surligné. */
function DocumentTab({ docId, r }: { docId: number; r: Resolved }) {
  const docs = useThread((s) => s.docs);
  const [view, setView] = useState<"pages" | "texte">("pages");
  const ev = evidenceOf(r);
  const page = ev?.page_no || (r?.kind === "chip" ? r.sources[0]?.page_no : 0) || 1;
  return (
    <>
      <div className="srch">
        <span className="nm ell">{docName(docId, docs)}</span>
        <span className="grow" />
        <span className="seg pol" role="group" aria-label="Affichage" style={{ margin: 0 }}>
          <button className={view === "pages" ? "on" : ""} aria-pressed={view === "pages"} onClick={() => setView("pages")}>Pages</button>
          <button className={view === "texte" ? "on" : ""} aria-pressed={view === "texte"} onClick={() => setView("texte")}>Texte</button>
        </span>
      </div>
      {view === "pages" ? <PageView docId={docId} page={page} ev={ev} /> : <DocumentText docId={docId} r={r} />}
    </>
  );
}

function DocumentText({ docId, r }: { docId: number; r: Resolved }) {
  const q = useDocumentMarkdown(docId);
  const md = q.data ?? "";
  const span = useMemo(() => {
    if (!md) return null;
    const ev = evidenceOf(r);
    if (ev) return locate(md, ev);
    if (r?.kind === "chip") {
      // pas de nombre précis : surligne le début du premier passage cité
      const first = r.sources[0]?.content.split("\n").map((l) => l.trim()).find((l) => l.length > 24 && !/[[\]|#*_`]/.test(l));
      const probe = first?.slice(0, 80);
      const i = probe ? md.indexOf(probe) : -1;
      return i >= 0 ? ([i, i + probe!.length] as [number, number]) : null;
    }
    return null;
  }, [md, r]);
  return (
    <>
      {q.isLoading && (
        <div className="doc">
          {[90, 70, 80, 60].map((w, i) => <div key={i} className="sk" style={{ width: `${w}%` }} />)}
        </div>
      )}
      {q.isError && <p className="t2">Ce document n'a pas encore de texte lisible.</p>}
      {md && <MarkedMarkdown content={md} span={span} />}
    </>
  );
}

export function ContextPane({
  src, tab, onTab, onClose, onNav,
}: {
  src: string; tab: string; onTab: (t: string) => void; onClose: () => void; onNav: (ref: string, tab?: string) => void;
}) {
  const messages = useThread((s) => s.messages);
  const r = useMemo(() => resolveRef(src, messages), [src, messages]);
  const docId = docOf(r);
  const isDoc = r?.kind === "doc";
  const [order, setOrder] = useState<string[]>([]);
  useLayer(true, LEVEL.pane, onClose);

  useEffect(() => setOrder(refOrder()), [src, messages]);
  const i = order.indexOf(src);
  const step = (d: number) => order.length && onNav(order[(i + d + order.length) % order.length]);

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, [contenteditable]") || ((e.metaKey || e.ctrlKey || e.altKey) && !e.getModifierState("AltGraph"))) return; // AZERTY : [ et ] demandent AltGr
      if (e.key === "[" || e.key === "]") {
        e.preventDefault();
        step(e.key === "]" ? 1 : -1);
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });

  const tabs: [string, string][] = isDoc ? [["source", "Détails"], ["doc", "Document"]] : [["source", "Source"], ["doc", "Document"]];
  const showNav = !isDoc && tab === "source" && i >= 0 && order.length > 1;
  // a chip or trace from a message no longer in view (another chat): nothing to show
  const missing = !r;

  return (
    <>
      <div className="pane-h" role="tablist">
        {tabs.map(([k, l]) => (
          <button key={k} className={`tab ${k === tab ? "on" : ""}`} role="tab" aria-selected={k === tab} onClick={() => onTab(k)} disabled={k === "doc" && !docId}>
            {l}
          </button>
        ))}
        <span className="grow" />
        {showNav && (
          <span className="pnav">
            <button className="ib cp" onClick={() => step(-1)} title="Source précédente ( [ )" aria-label="Source précédente"><Ic icon={ChevronLeft} /></button>
            <span className="num">{i + 1} sur {order.length}</span>
            <button className="ib cp" onClick={() => step(1)} title="Source suivante ( ] )" aria-label="Source suivante"><Ic icon={ChevronRight} /></button>
          </span>
        )}
        <button className="ib" onClick={onClose} title="Fermer (Échap)" aria-label="Fermer le volet"><Ic icon={X} /></button>
      </div>
      <div className="pane-b" id="paneb">
        {missing && <p className="t2">Cette source appartient à un message qui n'est pas ouvert.</p>}
        {r && tab === "doc" && docId ? (
          <DocumentTab key={`${docId}:${src}`} docId={docId} r={r} />
        ) : r && isDoc ? (
          <DocDetails docId={r.docId} onOpen={() => onTab("doc")} onClose={onClose} />
        ) : r ? (
          <SourceTab key={src} r={r} onOpenDoc={(d) => (d && d !== docId ? onNav(`d:${d}`, "doc") : onTab("doc"))} />
        ) : null}
      </div>
    </>
  );
}

