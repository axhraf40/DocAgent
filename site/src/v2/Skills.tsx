/**
 * Compétences : des consignes que l'assistant suit pour un genre de demande,
 * au format ouvert Agent Skills (SKILL.md).
 *
 * L'assistant en charge une quand la demande correspond à sa description, ou
 * quand le message commence par /nom. Une compétence personnelle suit son
 * auteur dans tous ses espaces ; celles de l'espace sont partagées.
 *
 * Rien n'est enregistré sans relecture : les imports et les brouillons de
 * l'IA s'ouvrent dans l'éditeur, avec les mêmes contrôles que le serveur.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { create } from "zustand";
import {
  AlertTriangle, Download, FileText, MoreHorizontal, Pencil, Plus, Send, Sparkles, Trash2, Upload, Users, User, X,
} from "lucide-react";
import { toast } from "sonner";
import { ApiError } from "@/lib/api";
import {
  type Skill, type SkillChecks, type SkillDraft, type SkillIssue, type SkillScope,
  checkSkill, draftSkill, exportSkill, importSkill, type DraftFrom,
  useCanEdit, useCreateSkill, useDeleteSkill, useSkill, useSkills, useUpdateSkill,
} from "./data";
import { ConfirmDialog, Dialog, Ic, MenuButton } from "./ui";
import { dayText, num, plural } from "./usage";
import { useSubmitSkill } from "./catalog";

export const NAME_RE = /^[a-z0-9]+(-[a-z0-9]+)*$/;
const DESCRIPTION_MAX = 1024;
const BODY_SOFT_LINES = 500;

const SOURCE: Record<string, string> = {
  manual: "", ai_chat: "Brouillon tiré d'une conversation", ai_brief: "Brouillon de l'IA", import: "Importée", catalog: "Vient du catalogue",
};

/** Un brouillon transmis à l'éditeur depuis un autre écran. */
interface DraftHandoff {
  draft: SkillDraft | null;
  checks: SkillChecks | null;
  put: (draft: SkillDraft, checks?: SkillChecks | null) => void;
  clear: () => void;
}

export const useSkillDraft = create<DraftHandoff>((set) => ({
  draft: null,
  checks: null,
  put: (draft, checks = null) => set({ draft, checks }),
  clear: () => set({ draft: null, checks: null }),
}));

/** Demande au modèle un brouillon tiré d'une conversation, puis l'ouvre dans l'éditeur sans l'enregistrer. */
export async function draftFrom(
  ws: number, from: DraftFrom, go: (path: string) => void,
): Promise<"opened" | "none" | "failed"> {
  const t = toast.loading("suggestion_id" in from ? "Rédaction de la compétence…" : "Rédaction d'une compétence à partir de cette conversation…");
  try {
    const r = await draftSkill(ws, from);
    if (!r.draft) {
      toast(r.reason || "Cette conversation ne contient pas de méthode à réutiliser.", { id: t });
      return "none";
    }
    toast.dismiss(t);
    useSkillDraft.getState().put(r.draft, { errors: r.errors, warnings: r.warnings });
    go(`/w/${ws}/skills?edit=new`);
    return "opened";
  } catch (e) {
    toast.error((e as Error).message || "La compétence n'a pas pu être rédigée", { id: t });
    return "failed";
  }
}

export const draftFromChat = (ws: number, chatId: number, go: (path: string) => void) =>
  draftFrom(ws, { chat_id: chatId }, go);

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

export function SkillsPage({ ws }: { ws: number }) {
  const [sp, setSp] = useSearchParams();
  const edit = sp.get("edit");
  const open = (v: string | null) => {
    const next = new URLSearchParams(sp);
    if (v) next.set("edit", v);
    else next.delete("edit");
    setSp(next);
  };
  if (edit)
    return <SkillEditor key={edit} ws={ws} id={edit === "new" ? null : Number(edit)} onDone={() => open(null)} />;
  return <SkillList ws={ws} onOpen={open} />;
}

function SkillList({ ws, onOpen }: { ws: number; onOpen: (v: string) => void }) {
  const list = useSkills(ws);
  const update = useUpdateSkill(ws);
  const del = useDeleteSkill(ws);
  const put = useSkillDraft((s) => s.put);
  const canEdit = useCanEdit(ws);
  const [deleting, setDeleting] = useState<Skill | null>(null);
  const [sending, setSending] = useState<Skill | null>(null);
  const [briefing, setBriefing] = useState(false);
  const file = useRef<HTMLInputElement>(null);

  const skills = list.data?.skills ?? [];
  const personal = skills.filter((s) => s.scope === "personal");
  const shared = skills.filter((s) => s.scope === "workspace");
  const own = new Set(personal.filter((s) => s.enabled).map((s) => s.name));
  const fail = (e: unknown) => toast.error((e as Error).message || "Une erreur est survenue");

  const onImport = async (f: File) => {
    const t = toast.loading(`Lecture de ${f.name}…`);
    try {
      const r = await importSkill(ws, f);
      toast.dismiss(t);
      put(r.draft, { errors: r.errors, warnings: r.warnings });
      onOpen("new");
    } catch (e) {
      toast.error((e as Error).message || "Le fichier n'a pas pu être lu", { id: t });
    }
  };

  const row = (s: Skill) => (
    <li key={s.id} className={s.enabled ? "" : "off"}>
      <button className="pmain" onClick={() => onOpen(String(s.id))} title={s.can_edit ? "Modifier" : "Voir"}>
        <span className="tt mono">/{s.name}</span>
        <span className="t2 clamp2">{s.description}</span>
        <span className="cap">
          {[
            s.enabled ? null : "Désactivée",
            s.scope === "workspace" && s.enabled && own.has(s.name) ? `Votre propre /${s.name} est utilisée à la place` : null,
            s.use_count ? `Utilisée ${num(s.use_count)} fois` : "Pas encore utilisée",
            s.last_used_at ? `dernière fois ${dayText(s.last_used_at)}` : null,
            SOURCE[s.source] || null,
            s.file_names.length ? plural(s.file_names.length, "fichier") : null,
          ].filter(Boolean).join(" · ")}
        </span>
      </button>
      {s.can_edit && (
        <label className="switch" title={s.enabled ? "Active\u00a0: l'assistant peut l'utiliser" : "Désactivée\u00a0: l'assistant l'ignore"}>
          <input
            type="checkbox"
            role="switch"
            aria-label={`Utiliser /${s.name}`}
            checked={s.enabled}
            onChange={(e) => update.mutate({ id: s.id, enabled: e.target.checked }, { onError: fail })}
          />
          <span aria-hidden />
        </label>
      )}
      <MenuButton className="ib" label={`Actions pour ${s.name}`} align="right" width={200} items={[
        { label: s.can_edit ? "Modifier" : "Voir", icon: Pencil, onSelect: () => onOpen(String(s.id)) },
        { label: "Exporter en .zip", icon: Download, onSelect: () => exportSkill(ws, s).catch(fail) },
        ...(s.can_edit && canEdit && s.source !== "catalog"
          ? [{ label: "Envoyer au catalogue", icon: Send, onSelect: () => setSending(s) }] : []),
        ...(s.can_edit ? [{ label: "Supprimer", icon: Trash2, onSelect: () => setDeleting(s) }] : []),
      ]}>
        <Ic icon={MoreHorizontal} />
      </MenuButton>
    </li>
  );

  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col">
          <div className="row flex-wrap" style={{ gap: 8 }}>
            <h1 className="ph1">Compétences</h1>
            <span className="grow" />
            <button className="btn sec" onClick={() => file.current?.click()}><Ic icon={Upload} />Importer</button>
            <input ref={file} type="file" hidden accept=".md,.zip" aria-label="Importer une compétence"
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = "";
                if (f) onImport(f);
              }} />
            <button className="btn sec" onClick={() => setBriefing(true)}><Ic icon={Sparkles} />Rédiger avec l'IA</button>
            <button className="btn lg pri" onClick={() => onOpen("new")}><Ic icon={Plus} />Nouvelle compétence</button>
          </div>
          <p className="t2" style={{ marginTop: 4 }}>
            Des consignes que l'assistant suit pour un genre de demande&nbsp;: les étapes, la forme, les vérifications. Il s'en
            sert quand votre demande correspond à la description, ou quand votre message commence par <span className="mono">/nom</span>.
            Une compétence change sa façon de répondre, jamais ce qu'il peut lire&nbsp;: les réponses viennent toujours de vos documents et des outils activés, avec leurs sources.
          </p>

          {list.isLoading && <div className="sk" style={{ height: 96, marginTop: 24 }} />}
          {list.isError && <div className="notice err" style={{ marginTop: 24 }}>Les compétences n'ont pas pu être chargées.</div>}

          {list.isSuccess && (
            <>
              <h2 className="ph2"><Ic icon={User} className="t3 inline" />Vos compétences</h2>
              <p className="cap" style={{ margin: "-4px 0 12px" }}>Vous seul pouvez les utiliser, dans tous vos espaces.</p>
              {personal.length === 0 ? (
                <div className="empty">
                  Aucune compétence. Écrivez-en une, importez un fichier SKILL.md, ou ouvrez une conversation et choisissez
                  «&nbsp;Créer une compétence&nbsp;» dans son menu.
                </div>
              ) : (
                <ul className="plist" aria-label="Vos compétences">{personal.map(row)}</ul>
              )}

              <h2 className="ph2"><Ic icon={Users} className="t3 inline" />Compétences de l'espace</h2>
              <p className="cap" style={{ margin: "-4px 0 12px" }}>
                Tous les membres de l'espace peuvent les utiliser.{" "}
                {list.data.can_share ? "Les éditeurs et les propriétaires peuvent les modifier." : "Seuls les éditeurs et les propriétaires peuvent en ajouter ou les modifier."}
                {" "}À nom égal, votre propre compétence est utilisée.
              </p>
              {shared.length === 0 ? (
                <div className="empty">Aucune compétence dans l'espace.</div>
              ) : (
                <ul className="plist" aria-label="Compétences de l'espace">{shared.map(row)}</ul>
              )}
            </>
          )}
        </div>
      </div>
      {deleting && (
        <ConfirmDialog
          title="Supprimer la compétence&nbsp;?"
          body={<>/{deleting.name} sera supprimée{deleting.scope === "workspace" ? " pour tous les membres de l'espace" : ""}.
            Exportez-la d'abord pour en garder une copie.</>}
          action="Supprimer"
          onClose={() => setDeleting(null)}
          onConfirm={() => del.mutate(deleting.id, { onSuccess: () => toast("Compétence supprimée"), onError: fail })}
        />
      )}
      {sending && <SendDialog ws={ws} skill={sending} onClose={() => setSending(null)} />}
      {briefing && <BriefDialog ws={ws} onClose={() => setBriefing(false)} onDraft={(d, c) => (put(d, c), onOpen("new"))} />}
    </main>
  );
}

/** Envoie une compétence à l'administrateur ; une fois publiée, chaque espace peut l'installer. */
export function SendDialog({ ws, skill, onClose }: { ws: number; skill: Skill; onClose: () => void }) {
  const submit = useSubmitSkill(ws);
  const [note, setNote] = useState("");
  const send = () =>
    submit.mutate({ skill: skill.id, note: note.trim() }, {
      onSuccess: (v) => {
        toast.success(`/${skill.name} v${v.number} envoyée à l'administrateur`);
        onClose();
      },
      onError: (e) => toast.error((e as Error).message || "La compétence n'a pas pu être envoyée"),
    });
  return (
    <Dialog title={`Envoyer /${skill.name} au catalogue`} onClose={onClose}>
      <p className="t2" style={{ marginBottom: 12 }}>
        L'administrateur l'examine d'abord. Une fois publiée, <strong>tous les espaces</strong> du site peuvent la voir et
        l'installer&nbsp;: n'y laissez rien de confidentiel. Elle est envoyée telle qu'elle est maintenant&nbsp;; si vous la
        modifiez ensuite, il faudra la renvoyer.
      </p>
      <label className="flab" htmlFor="send-note">Message à l'administrateur (facultatif)</label>
      <textarea id="send-note" className="input" style={{ maxWidth: "none" }} rows={3} maxLength={4000} value={note}
        placeholder="À quoi elle sert, qui s'en sert" onChange={(e) => setNote(e.target.value)} />
      <div className="row" style={{ justifyContent: "flex-end", gap: 8, marginTop: 16 }}>
        <button className="btn ghost" onClick={onClose}>Annuler</button>
        <button className="btn pri" disabled={submit.isPending} onClick={send}><Ic icon={Send} />Envoyer</button>
      </div>
    </Dialog>
  );
}

function BriefDialog({ ws, onClose, onDraft }: {
  ws: number; onClose: () => void; onDraft: (d: SkillDraft, c: SkillChecks) => void;
}) {
  const [brief, setBrief] = useState("");
  const [busy, setBusy] = useState(false);
  const [none, setNone] = useState<string | null>(null);
  const submit = async () => {
    if (!brief.trim() || busy) return;
    setBusy(true);
    setNone(null);
    try {
      const r = await draftSkill(ws, { brief: brief.trim() });
      if (!r.draft) setNone(r.reason || "Le modèle n'a pas pu en tirer une compétence. Décrivez davantage la tâche.");
      else {
        onDraft(r.draft, { errors: r.errors, warnings: r.warnings });
        onClose();
      }
    } catch (e) {
      toast.error((e as Error).message || "Le brouillon n'a pas pu être rédigé");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog title="Rédiger une compétence avec l'IA" onClose={onClose}>
      <p className="t2" style={{ marginBottom: 16 }}>
        Dites à quoi sert la compétence et à quoi doivent ressembler les réponses. Vous pourrez modifier le brouillon avant de l'enregistrer. Un appel gratuit au modèle est utilisé.
      </p>
      <label className="flab" htmlFor="sb-brief">Que doit-elle faire&nbsp;?</label>
      <textarea id="sb-brief" className="input" style={{ maxWidth: "none" }} rows={5} maxLength={2000} value={brief}
        placeholder="Ex.&nbsp;: fiches pour les patients&nbsp;: phrases courtes, tableau des doses, puis les signes qui doivent faire consulter"
        onChange={(e) => setBrief(e.target.value)}
        onKeyDown={(e) => (e.metaKey || e.ctrlKey) && e.key === "Enter" && submit()} />
      {none && <div className="notice" role="status" style={{ marginTop: 12 }}>{none}</div>}
      <div className="row" style={{ marginTop: 24 }}>
        <span className="grow" />
        <button className="btn ghost" onClick={onClose}>Annuler</button>
        <button className="btn pri" onClick={submit} disabled={!brief.trim() || busy}>
          {busy ? "Rédaction…" : "Rédiger"}
        </button>
      </div>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// Éditeur
// ---------------------------------------------------------------------------

/** Les remarques sur un champ (« files » prend aussi « files/<chemin> »). */
function issuesOf(checks: SkillChecks | null, field: string) {
  const match = (i: SkillIssue) => i.field === field || (field === "files" && i.field.startsWith("files"));
  return { errors: (checks?.errors ?? []).filter(match), warnings: (checks?.warnings ?? []).filter(match) };
}

function Issues({ checks, field, id }: { checks: SkillChecks | null; field: string; id?: string }) {
  const { errors, warnings } = issuesOf(checks, field);
  if (!errors.length && !warnings.length) return null;
  return (
    <ul className="issues" id={id}>
      {errors.map((i, k) => <li key={`e${k}`} className="err"><Ic icon={X} />{i.message}</li>)}
      {warnings.map((i, k) => <li key={`w${k}`} className="warn"><Ic icon={AlertTriangle} />{i.message}</li>)}
    </ul>
  );
}

const FIELDS = ["name", "description", "body", "files"];

function SkillEditor({ ws, id, onDone }: { ws: number; id: number | null; onDone: () => void }) {
  const existing = useSkill(ws, id);
  const list = useSkills(ws);
  const create = useCreateSkill(ws);
  const update = useUpdateSkill(ws);
  const handed = useMemo(() => {
    const s = useSkillDraft.getState();
    const out = { draft: s.draft, checks: s.checks };
    return out;
  }, []);
  useEffect(() => () => useSkillDraft.getState().clear(), []);

  const [name, setName] = useState(handed.draft?.name ?? "");
  const [description, setDescription] = useState(handed.draft?.description ?? "");
  const [body, setBody] = useState(handed.draft?.body ?? "");
  const [files, setFiles] = useState<Record<string, string>>(handed.draft?.files ?? {});
  const [scope, setScope] = useState<SkillScope>("personal");
  const [checks, setChecks] = useState<SkillChecks | null>(handed.checks);
  const [busy, setBusy] = useState(false);
  const loaded = useRef(false);
  const source = handed.draft?.source ?? "manual";

  // compétence existante : le formulaire est rempli une fois
  useEffect(() => {
    const s = existing.data;
    if (!s || loaded.current) return;
    loaded.current = true;
    setName(s.name);
    setDescription(s.description);
    setBody(s.body);
    setFiles(s.files ?? {});
    setScope(s.scope);
  }, [existing.data]);

  const readOnly = !!existing.data && !existing.data.can_edit;
  const canShare = !!list.data?.can_share;

  // les contrôles du serveur, pendant la saisie
  const seq = useRef(0);
  useEffect(() => {
    if (readOnly || (id && !loaded.current)) return;
    if (!name && !description && !body) return;
    const n = ++seq.current;
    const t = setTimeout(() => {
      checkSkill(ws, { name, description, body, files })
        .then((r) => n === seq.current && setChecks(r))
        .catch(() => undefined);
    }, 400);
    return () => clearTimeout(t);
  }, [ws, id, name, description, body, files, readOnly, existing.data]);

  const errors = checks?.errors ?? [];
  const lines = body ? body.split("\n").length : 0;
  const other = errors.filter((i) => !FIELDS.some((f) => i.field === f || i.field.startsWith("files")));

  const save = async () => {
    if (busy || readOnly) return;
    setBusy(true);
    try {
      const out = id
        ? await update.mutateAsync({ id, name, description, body, files })
        : await create.mutateAsync({
            name, description, body, files, scope, source,
            license: handed.draft?.license ?? null,
            compatibility: handed.draft?.compatibility ?? null,
            metadata: handed.draft?.metadata ?? null,
          });
      toast.success(id ? "Compétence enregistrée" : `/${out.name} est prête. Commencez un message par /${out.name} pour l'utiliser.`);
      onDone();
    } catch (e) {
      if (e instanceof ApiError && e.status === 422 && e.data && typeof e.data === "object" && "errors" in e.data)
        setChecks(e.data as SkillChecks);
      toast.error((e as Error).message || "La compétence n'a pas pu être enregistrée");
    } finally {
      setBusy(false);
    }
  };

  if (id && existing.isLoading) return <main className="main"><div className="page-col"><div className="sk" style={{ height: 240 }} /></div></main>;
  if (id && existing.isError) return (
    <main className="main"><div className="page-col"><div className="notice err">Cette compétence n'a pas pu être chargée. Elle a peut-être été supprimée.</div>
      <button className="btn ghost" style={{ marginTop: 16 }} onClick={onDone}>Retour aux compétences</button></div></main>
  );

  const heading = readOnly ? `/${name}` : id ? "Modifier la compétence" : "Nouvelle compétence";
  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col skilled">
          <div className="row">
            <h1 className="ph1">{heading}</h1>
            <span className="grow" />
            <button className="btn ghost" onClick={onDone}>{readOnly ? "Retour" : "Annuler"}</button>
            {!readOnly && (
              <button className="btn pri" onClick={save} disabled={busy || errors.length > 0 || !name || !description || !body}>
                {busy ? "Enregistrement…" : "Enregistrer"}
              </button>
            )}
          </div>
          {source !== "manual" && !id && (
            <div className="notice" role="note" style={{ marginTop: 16 }}>
              <strong>{source === "import" ? "Importée\u00a0: relisez-la avant de l'enregistrer." : "Rédigée par l'IA\u00a0: relisez-la avant de l'enregistrer."}</strong>{" "}
              Une compétence change les réponses de tous ceux qui l'utilisent. Vérifiez que les étapes sont bien celles que vous voulez.
            </div>
          )}
          {readOnly && (
            <div className="notice" role="note" style={{ marginTop: 16 }}>
              Seuls les éditeurs et les propriétaires peuvent modifier les compétences de l'espace. Vous pouvez l'utiliser, ou l'exporter puis importer votre propre copie.
            </div>
          )}

          <label className="flab" htmlFor="sk-name" style={{ marginTop: 24 }}>Nom</label>
          <div className="row" style={{ gap: 4 }}>
            <span className="t3 mono">/</span>
            <input id="sk-name" className="input mono" style={{ maxWidth: 420 }} maxLength={64} value={name} disabled={readOnly}
              placeholder="fiche-patient" aria-describedby="sk-name-h"
              onChange={(e) => setName(e.target.value)}
              onBlur={() => setName((v) => v.trim())} />
          </div>
          <p className="cap" id="sk-name-h">Lettres minuscules, chiffres et traits d'union. On le tape après / pour choisir la compétence.</p>
          <Issues checks={checks} field="name" />

          <label className="flab" htmlFor="sk-desc" style={{ marginTop: 20 }}>Description</label>
          <textarea id="sk-desc" className="input" style={{ maxWidth: "none" }} rows={3} maxLength={DESCRIPTION_MAX}
            value={description} disabled={readOnly}
            placeholder="Rédige une fiche d'une page pour un patient. À utiliser quand on demande une fiche ou une explication simple."
            onChange={(e) => setDescription(e.target.value)} />
          <p className="cap">
            Ce qu'elle fait et quand l'utiliser. L'assistant ne lit que ce texte pour décider. {description.length}/{DESCRIPTION_MAX}
          </p>
          <Issues checks={checks} field="description" />

          <label className="flab" htmlFor="sk-body" style={{ marginTop: 20 }}>Consignes</label>
          <textarea id="sk-body" className="input mono" style={{ maxWidth: "none" }} rows={16} value={body} disabled={readOnly}
            placeholder={"1. Chercher les recommandations sur le sujet.\n2. Répondre avec un tableau\u00a0: Médicament | Dose | Précautions.\n3. Écrire des phrases courtes, sans jargon.\n4. Finir par «\u00a0Consultez si\u00a0:\u00a0»."}
            onChange={(e) => setBody(e.target.value)} />
          <p className="cap">
            Markdown accepté. Lues quand la compétence est utilisée. {plural(lines, "ligne")}
            {lines > BODY_SOFT_LINES ? " (des consignes longues ralentissent chaque réponse)" : ""}
          </p>
          <Issues checks={checks} field="body" />

          {Object.keys(files).length > 0 && (
            <>
              <div className="flab" style={{ marginTop: 20 }}>Fichiers</div>
              <p className="cap" style={{ marginBottom: 8 }}>L'assistant ne lit un fichier que si les consignes le demandent.</p>
              <ul className="plist" aria-label="Fichiers de cette compétence">
                {Object.entries(files).sort().map(([path, content]) => (
                  <li key={path}>
                    <span className="pmain" style={{ cursor: "default" }}>
                      <span className="row mono" style={{ gap: 6 }}><Ic icon={FileText} className="t3" />{path}</span>
                      <span className="cap">{plural(content.length, "caractère")}</span>
                    </span>
                    {!readOnly && (
                      <button className="ib" aria-label={`Retirer ${path}`} title="Retirer"
                        onClick={() => setFiles(({ [path]: _, ...rest }) => rest)}>
                        <Ic icon={X} />
                      </button>
                    )}
                  </li>
                ))}
              </ul>
              <Issues checks={checks} field="files" />
            </>
          )}

          {!id && (
            <fieldset className="scope" style={{ marginTop: 20 }}>
              <legend className="flab">Qui peut l'utiliser</legend>
              <label className="row" style={{ gap: 8 }}>
                <input type="radio" name="scope" checked={scope === "personal"} onChange={() => setScope("personal")} />
                Moi seulement, dans tous mes espaces
              </label>
              <label className="row" style={{ gap: 8 }} title={canShare ? undefined : "Seuls les éditeurs et les propriétaires peuvent partager une compétence"}>
                <input type="radio" name="scope" checked={scope === "workspace"} disabled={!canShare}
                  onChange={() => setScope("workspace")} />
                Tous les membres de l'espace{!canShare && <span className="t3"> (éditeurs et propriétaires)</span>}
              </label>
            </fieldset>
          )}
          {id && existing.data && (
            <p className="cap" style={{ marginTop: 20 }}>
              {existing.data.scope === "workspace" ? "Partagée avec tous les membres de l'espace." : "Vous seul pouvez l'utiliser, dans tous vos espaces."}
              {existing.data.use_count ? ` Utilisée ${num(existing.data.use_count)} fois.` : ""}
            </p>
          )}
          {other.length > 0 && (
            <ul className="issues">
              {other.map((i, k) => <li key={k} className="err"><Ic icon={X} />{i.field}: {i.message}</li>)}
            </ul>
          )}
          {!readOnly && (
            <p className="cap" style={{ marginTop: 24 }}>
              Pour l'essayer après l'enregistrement, commencez un message par <span className="mono">/{NAME_RE.test(name) ? name : "nom"}</span> ou posez une
              question qui correspond à la description.
            </p>
          )}
        </div>
      </div>
    </main>
  );
}
