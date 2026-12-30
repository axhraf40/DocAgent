/**
 * Une page d'un document, telle qu'imprimée : la preuve d'une réponse de
 * DocAgent est l'image de la page. Dessous, l'extrait cité, le texte lu et les
 * éléments visuels (tableaux, graphiques, schémas) décrits par le modèle.
 */
import { useMemo, useState, type ReactNode } from "react";
import { ChevronLeft, ChevronRight, ExternalLink, ZoomIn, ZoomOut } from "lucide-react";
import { useThread } from "./ctx";
import { pageImage, pdfUrl, usePage } from "./data";
import { MarkedMarkdown, MiniTable, Quote, docName, locate } from "./Evidence";
import { Ic } from "./ui";
import type { Evidence } from "./types";

const ZOOMS = [1, 1.5, 2, 3];

/** Champ « Page [3] sur 48 » : Entrée ou la perte du focus change de page. */
function PageField({ page, pages, onPage }: { page: number; pages: number; onPage: (n: number) => void }) {
  const [text, setText] = useState(String(page));
  const [shown, setShown] = useState(page);
  if (shown !== page) {
    setShown(page);
    setText(String(page));
  }
  const go = () => {
    const n = Math.round(Number(text));
    if (n >= 1 && (!pages || n <= pages)) onPage(n);
    else setText(String(page));
  };
  return (
    <span className="pgf num">
      Page
      <input
        aria-label="Numéro de page"
        inputMode="numeric"
        value={text}
        onChange={(e) => setText(e.target.value)}
        onBlur={go}
        onKeyDown={(e) => e.key === "Enter" && go()}
      />
      {pages > 0 && `sur ${pages}`}
    </span>
  );
}

export function PageView({ docId, page: first, ev, fallback }: {
  docId: number;
  page: number;
  /** le nombre ou l'extrait à montrer sur la page citée */
  ev?: Evidence;
  /** affiché quand le contenu de la page ne peut pas être lu */
  fallback?: ReactNode;
}) {
  const docs = useThread((s) => s.docs);
  const [page, setPage] = useState(first);
  const [zoom, setZoom] = useState(0);
  const [broken, setBroken] = useState<number | null>(null);
  const q = usePage(docId, page);
  const content = q.data?.page === page ? q.data : undefined;
  const pages = q.data?.pages || docs.get(docId)?.page_count || 0;
  const cited = page === first ? ev : undefined;
  const textSpan = useMemo(() => (cited && content?.text ? locate(content.text, cited) : null), [cited, content]);
  const visualSpan = useMemo(() => (cited && content?.visual_text ? locate(content.visual_text, cited) : null), [cited, content]);
  const go = (n: number) => {
    setBroken(null);
    setPage(n);
  };
  return (
    <div className="pv">
      <div className="pvbar">
        <button className="ib cp" title="Page précédente" aria-label="Page précédente" disabled={page <= 1} onClick={() => go(page - 1)}><Ic icon={ChevronLeft} /></button>
        <PageField page={page} pages={pages} onPage={go} />
        <button className="ib cp" title="Page suivante" aria-label="Page suivante" disabled={!!pages && page >= pages} onClick={() => go(page + 1)}><Ic icon={ChevronRight} /></button>
        <span className="grow" />
        <button className="ib cp" title="Réduire" aria-label="Réduire" disabled={zoom === 0} onClick={() => setZoom(zoom - 1)}><Ic icon={ZoomOut} /></button>
        <button className="ib cp" title="Agrandir" aria-label="Agrandir" disabled={zoom === ZOOMS.length - 1} onClick={() => setZoom(zoom + 1)}><Ic icon={ZoomIn} /></button>
        <a className="btn ghost cp" href={pdfUrl(docId, page)} target="_blank" rel="noreferrer" title="Ouvrir le PDF dans un nouvel onglet">
          PDF
          <Ic icon={ExternalLink} />
        </a>
      </div>
      {broken === page ? (
        <div className="pvimg none t2">L'image de cette page n'est pas disponible.</div>
      ) : (
        <div className="pvimg" tabIndex={0} role="group" aria-label={`Page ${page} de ${docName(docId, docs)}`}>
          <img
            key={page}
            src={pageImage(docId, page)}
            alt={content?.summary || `Page ${page}`}
            style={{ width: `${ZOOMS[zoom] * 100}%` }}
            onError={() => setBroken(page)}
          />
        </div>
      )}
      {content?.summary && <p className="cap" style={{ marginTop: 8 }}>{content.summary}</p>}
      {cited && (
        <>
          <div className="secl">Extrait cité</div>
          {cited.table ? <MiniTable ev={cited} /> : <blockquote className="pvq"><Quote text={cited.quote} mark={cited.mark} /></blockquote>}
        </>
      )}
      {q.isLoading && <div style={{ marginTop: 24 }}>{[90, 70, 80].map((w) => <div key={w} className="sk" style={{ width: `${w}%` }} />)}</div>}
      {q.isError && page === first && fallback}
      {content && !content.read && <p className="sm t2" style={{ marginTop: 16 }}>Le modèle de vision n'a pas encore lu cette page.</p>}
      {content?.text && (
        <>
          <div className="secl">Texte lu</div>
          <div className="doc raw">{textSpan ? <Quote text={content.text} mark={textSpan} /> : content.text}</div>
        </>
      )}
      {content?.visual_text && (
        <>
          <div className="secl">Tableaux et figures</div>
          <MarkedMarkdown content={content.visual_text} span={visualSpan} scroll={false} />
        </>
      )}
    </div>
  );
}
