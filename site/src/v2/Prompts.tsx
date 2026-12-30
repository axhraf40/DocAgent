/**
 * Questions enregistrées et questions posées le plus souvent dans un espace
 * (regroupées par sens sur le serveur). Visibles de leur auteur seulement.
 *
 * Une question enregistrée va dans la zone de question ; une question fréquente est
 * complète, donc posée tout de suite sur une nouvelle conversation. Depuis
 * cette page, les deux ouvrent une nouvelle conversation, sans rien envoyer.
 */
import { plainText } from "./markdown";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Bookmark, BookmarkCheck, MoreHorizontal, Pencil, Plus, Repeat, Search, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import {
  type FrequentQuestion, type SavedPrompt,
  useDeletePrompt, useEditPrompt, useForgetFrequent, useMarkPromptUsed, usePromptLibrary, useSavePrompt,
} from "./data";
import { normKey, useDraft } from "./library";
import { useSignedIn } from "./prefs";
import { ConfirmDialog, Dialog, Ic, MenuButton } from "./ui";
import { dayText, num, plural } from "./usage";


function useSavedLookup(ws: number, enabled: boolean) {
  const lib = usePromptLibrary(ws, enabled);
  return useMemo(() => {
    const m = new Map<string, SavedPrompt>();
    for (const p of lib.data?.saved ?? []) m.set(normKey(p.text), p);
    return m;
  }, [lib.data]);
}

/** Marque-page sur une question posée : l'enregistrer, ou la retirer. Réservé aux comptes. */
export function SaveToggle({ ws, text }: { ws: number; text: string }) {
  const signedIn = useSignedIn();
  const saved = useSavedLookup(ws, signedIn).get(normKey(text));
  const save = useSavePrompt(ws);
  const del = useDeletePrompt(ws);
  const nav = useNavigate();
  const busy = save.isPending || del.isPending;
  if (!signedIn) return null;
  const click = () => {
    if (busy) return;
    if (saved) {
      del.mutate(saved.id, {
        onSuccess: () => toast("Question retirée"),
        onError: (e) => toast.error((e as Error).message || "La question n'a pas pu être retirée"),
      });
    } else {
      save.mutate({ text }, {
        onSuccess: () => toast.success("Question enregistrée", {
          action: { label: "Ouvrir", onClick: () => nav(`/w/${ws}/prompts`) },
        }),
        onError: (e) => toast.error((e as Error).message || "La question n'a pas pu être enregistrée"),
      });
    }
  };
  return (
    <button
      className={`ib savep ${saved ? "on" : ""}`}
      onClick={click}
      disabled={busy}
      aria-pressed={!!saved}
      aria-label={saved ? "Retirer des questions enregistrées" : "Enregistrer la question"}
      title={saved ? "Enregistrée. Cliquez pour la retirer" : "Enregistrer la question"}
    >
      <Ic icon={saved ? BookmarkCheck : Bookmark} />
    </button>
  );
}

/** Sur une nouvelle conversation : les questions fréquentes et les questions enregistrées. */
export function LibraryStrip({ ws, onAsk }: { ws: number; onAsk: (text: string) => void }) {
  const lib = usePromptLibrary(ws, useSignedIn());
  const used = useMarkPromptUsed(ws);
  const put = useDraft((s) => s.put);
  const nav = useNavigate();
  const frequent = (lib.data?.frequent ?? []).slice(0, 3);
  const saved = (lib.data?.saved ?? []).slice(0, 3);
  if (!frequent.length && !saved.length) return null;
  return (
    <div className={frequent.length && saved.length ? "lib two" : "lib"}>
      {frequent.length > 0 && (
        <div className="sugg" role="group" aria-label="Questions que vous posez souvent">
          <div className="cap" style={{ marginBottom: -4 }}>Vous demandez souvent</div>
          {frequent.map((f) => (
            <button key={f.id} onClick={() => onAsk(f.text)} title={`Posée ${num(f.count)} fois`}>
              <Ic icon={Repeat} className="t3" />
              <span className="grow sq clamp2">{plainText(f.text)}</span>
              <span className="cap sgsrc">{f.count}×</span>
            </button>
          ))}
        </div>
      )}
      {saved.length > 0 && (
        <div className="sugg" role="group" aria-label="Vos questions enregistrées">
          <div className="cap" style={{ marginBottom: -4 }}>Vos questions enregistrées</div>
          {saved.map((p) => (
            <button key={p.id} onClick={() => (put(p.text), used.mutate(p.id))} title="Mettre dans la zone de question">
              <Ic icon={Bookmark} className="t3" />
              <span className="grow sq clamp2">{p.title || plainText(p.text)}</span>
              {p.all_workspaces && <span className="cap sgsrc">Tous les espaces</span>}
            </button>
          ))}
        </div>
      )}
      <button className="btn ghost cp libmore" onClick={() => nav(`/w/${ws}/prompts`)}>Toutes les questions</button>
    </div>
  );
}

/** Question nouvelle ou modifiée : texte, nom facultatif, portée. */
function PromptEditor({
  initial, onClose, onSubmit, heading,
}: {
  initial?: Partial<SavedPrompt>;
  heading: string;
  onClose: () => void;
  onSubmit: (p: { text: string; title: string | null; all_workspaces: boolean }) => Promise<unknown>;
}) {
  const [text, setText] = useState(initial?.text ?? "");
  const [title, setTitle] = useState(initial?.title ?? "");
  const [all, setAll] = useState(initial?.all_workspaces ?? false);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    if (!text.trim() || busy) return;
    setBusy(true);
    try {
      await onSubmit({ text: text.trim(), title: title.trim() || null, all_workspaces: all });
      onClose();
    } catch (e) {
      toast.error((e as Error).message || "La question n'a pas pu être enregistrée");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog title={heading} onClose={onClose}>
      <label className="flab" htmlFor="pe-text">Question</label>
      <textarea
        id="pe-text"
        className="input"
        style={{ maxWidth: "none" }}
        rows={5}
        maxLength={4000}
        value={text}
        placeholder="Ex.&nbsp;: résume les contre-indications et cite chaque source"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => (e.metaKey || e.ctrlKey) && e.key === "Enter" && submit()}
      />
      <label className="flab" htmlFor="pe-title" style={{ marginTop: 16 }}>Nom <span className="t3">(facultatif)</span></label>
      <input id="pe-title" className="input" style={{ maxWidth: "none" }} maxLength={120} value={title}
        placeholder="Affiché à la place de la question dans les listes" onChange={(e) => setTitle(e.target.value)} />
      <label className="row" style={{ gap: 8, marginTop: 16 }}>
        <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} />
        La proposer dans tous mes espaces
      </label>
      <div className="row" style={{ marginTop: 24 }}>
        <span className="grow" />
        <button className="btn ghost" onClick={onClose}>Annuler</button>
        <button className="btn pri" onClick={submit} disabled={!text.trim() || busy}>Enregistrer</button>
      </div>
    </Dialog>
  );
}

export function PromptsPage({ ws }: { ws: number }) {
  const lib = usePromptLibrary(ws);
  const save = useSavePrompt(ws);
  const edit = useEditPrompt(ws);
  const del = useDeletePrompt(ws);
  const used = useMarkPromptUsed(ws);
  const forget = useForgetFrequent(ws);
  const put = useDraft((s) => s.put);
  const nav = useNavigate();
  const [q, setQ] = useState("");
  const [editing, setEditing] = useState<SavedPrompt | "new" | null>(null);
  const [deleting, setDeleting] = useState<SavedPrompt | null>(null);

  const saved = lib.data?.saved ?? [];
  const frequent = lib.data?.frequent ?? [];
  const v = q.trim().toLowerCase();
  const shown = v ? saved.filter((p) => `${p.title ?? ""} ${p.text}`.toLowerCase().includes(v)) : saved;
  const pickText = (text: string) => (put(text), nav(`/w/${ws}`));
  const fail = (e: unknown) => toast.error((e as Error).message || "Une erreur est survenue");

  const forgetOne = (f: FrequentQuestion) =>
    forget.mutate(f.id, { onSuccess: () => toast("Retirée de vos questions fréquentes"), onError: fail });

  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col">
          <div className="row flex-wrap">
            <h1 className="ph1">Questions</h1>
            <span className="grow" />
            <button className="btn lg pri" onClick={() => setEditing("new")}><Ic icon={Plus} />Nouvelle question</button>
          </div>
          <p className="t2" style={{ marginTop: 4 }}>
            Vos questions enregistrées et celles que vous posez le plus dans cet espace. Vous seul pouvez les voir.
          </p>

          <h2 className="ph2">Enregistrées</h2>
          {saved.length > 4 && (
            <div className="toolbar" style={{ marginTop: 8 }}>
              <label className="search">
                <Ic icon={Search} />
                <input placeholder="Rechercher une question" aria-label="Rechercher une question" value={q} onChange={(e) => setQ(e.target.value)} />
              </label>
            </div>
          )}
          {lib.isLoading && <div className="sk" style={{ height: 96 }} />}
          {lib.isError && <div className="notice err">Vos questions n'ont pas pu être chargées.</div>}
          {lib.isSuccess && saved.length === 0 && (
            <div className="empty">
              Aucune question enregistrée. Gardez-en une d'une conversation avec <Ic icon={Bookmark} className="t3 inline" />, ou ajoutez-en une avec «&nbsp;Nouvelle question&nbsp;».
            </div>
          )}
          {shown.length > 0 && (
            <ul className="plist" aria-label="Questions enregistrées">
              {shown.map((p) => (
                <li key={p.id}>
                  <button className="pmain" onClick={() => (used.mutate(p.id), pickText(p.text))} title="Utiliser dans une nouvelle conversation">
                    {p.title && <span className="tt">{p.title}</span>}
                    <span className={p.title ? "t2 clamp2" : "clamp2"}>{plainText(p.text)}</span>
                    <span className="cap">
                      {p.all_workspaces ? "Tous les espaces · " : ""}
                      {p.use_count ? `Utilisée ${num(p.use_count)} fois` : "Pas encore utilisée"}
                    </span>
                  </button>
                  <MenuButton className="ib" label={`Actions pour ${p.title || plainText(p.text)}`} align="right" width={180} items={[
                    { label: "Modifier", icon: Pencil, onSelect: () => setEditing(p) },
                    { label: "Supprimer", icon: Trash2, onSelect: () => setDeleting(p) },
                  ]}>
                    <Ic icon={MoreHorizontal} />
                  </MenuButton>
                </li>
              ))}
            </ul>
          )}
          {saved.length > 0 && shown.length === 0 && <div className="empty">Aucune question ne correspond à «&nbsp;{q}&nbsp;».</div>}

          <h2 className="ph2">Questions fréquentes</h2>
          <p className="cap" style={{ margin: "-4px 0 12px" }}>
            Vos questions dans cet espace, regroupées par sens&nbsp;: les différentes façons de poser la même question comptent ensemble.
          </p>
          {lib.isSuccess && frequent.length === 0 && (
            <div className="empty">Les questions posées au moins deux fois apparaissent ici.</div>
          )}
          {frequent.length > 0 && (
            <ul className="plist" aria-label="Vos questions les plus fréquentes">
              {frequent.map((f) => (
                <li key={f.id}>
                  <button className="pmain" onClick={() => pickText(f.text)} title="Poser dans une nouvelle conversation">
                    <span className="clamp2">{plainText(f.text)}</span>
                    <span className="cap">
                      Posée {num(f.count)} fois{f.variants > 1 ? `, de ${f.variants} façons` : ""} · dernière fois {dayText(f.last_asked)}
                    </span>
                  </button>
                  {!f.saved && (
                    <button className="ib" aria-label={`Enregistrer «\u00a0${plainText(f.text)}\u00a0»`} title="Enregistrer la question"
                      onClick={() => save.mutate({ text: f.text }, { onSuccess: () => toast.success("Question enregistrée"), onError: fail })}>
                      <Ic icon={Bookmark} />
                    </button>
                  )}
                  <button className="ib" aria-label={`Retirer «\u00a0${plainText(f.text)}\u00a0» de cette liste`} title="Retirer de cette liste"
                    onClick={() => forgetOne(f)}>
                    <Ic icon={X} />
                  </button>
                </li>
              ))}
            </ul>
          )}
          {(lib.data?.pending ?? 0) > 0 && (
            <p className="cap" style={{ marginTop: 8 }}>
              {plural(lib.data!.pending, "question récente n'est pas encore comptée", "questions récentes ne sont pas encore comptées")}&nbsp;; elles le seront à la prochaine visite.
            </p>
          )}
        </div>
      </div>
      {editing && (
        <PromptEditor
          heading={editing === "new" ? "Nouvelle question" : "Modifier la question"}
          initial={editing === "new" ? undefined : editing}
          onClose={() => setEditing(null)}
          onSubmit={(p) => (editing === "new" ? save.mutateAsync(p) : edit.mutateAsync({ id: editing.id, ...p }))}
        />
      )}
      {deleting && (
        <ConfirmDialog
          title="Supprimer la question&nbsp;?"
          body={<>«&nbsp;{deleting.title || plainText(deleting.text)}&nbsp;» sera retirée de vos questions enregistrées.</>}
          action="Supprimer"
          onClose={() => setDeleting(null)}
          onConfirm={() => del.mutate(deleting.id, { onError: fail })}
        />
      )}
    </main>
  );
}
