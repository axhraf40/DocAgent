/** Actions sur un document : renommer, références, accès, lecture, suppression. Menu de la liste et volet de détails. */
import { useId, useState } from "react";
import { ExternalLink, Lock, LockOpen, Pencil, Quote, RotateCcw, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { useGuest } from "@/stores/authStore";
import {
  canResume, pdfUrl, useDeleteDocument, useEditDocument, useResumeDocument, useSetAccess, useWorkspaceList, type V2DocumentInfo,
} from "./data";
import { messageOf } from "./text";
import { ConfirmDialog, Dialog, PromptDialog, type MenuItem } from "./ui";

type Reference = Record<"title" | "publisher" | "date" | "url", string>;

const FIELDS: { key: keyof Reference; label: string; placeholder: string; max: number }[] = [
  { key: "title", label: "Titre", placeholder: "Prise en charge de l'hypertension artérielle de l'adulte", max: 200 },
  { key: "publisher", label: "Éditeur", placeholder: "Haute Autorité de santé (HAS)", max: 120 },
  { key: "date", label: "Date", placeholder: "septembre 2016", max: 120 },
  { key: "url", label: "Lien", placeholder: "https://…", max: 2000 },
];

function ReferenceDialog({ doc, onSave, onClose }: { doc: V2DocumentInfo; onSave: (r: Reference) => Promise<unknown>; onClose: () => void }) {
  const id = useId();
  const [v, setV] = useState<Reference>({ title: doc.title ?? "", publisher: doc.publisher ?? "", date: doc.date ?? "", url: doc.url ?? "" });
  const [busy, setBusy] = useState(false);
  const badUrl = !!v.url.trim() && !/^https?:\/\/\S+$/i.test(v.url.trim());
  const save = async () => {
    if (busy || badUrl) return;
    setBusy(true);
    try {
      await onSave({ title: v.title.trim(), publisher: v.publisher.trim(), date: v.date.trim(), url: v.url.trim() });
      onClose();
    } catch (e) {
      toast.error(messageOf(e, "La modification a échoué."));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog title="Références du document" onClose={onClose}>
      <p className="t2" style={{ marginBottom: 16 }}>Elles apparaissent avec les réponses qui citent ce document.</p>
      {FIELDS.map((f) => (
        <div key={f.key} style={{ marginBottom: 12 }}>
          <label className="flab" htmlFor={`${id}-${f.key}`}>{f.label}</label>
          <input
            id={`${id}-${f.key}`}
            className="input"
            style={{ maxWidth: "none" }}
            value={v[f.key]}
            placeholder={f.placeholder}
            maxLength={f.max}
            onChange={(e) => setV({ ...v, [f.key]: e.target.value })}
            onKeyDown={(e) => e.key === "Enter" && save()}
          />
          {f.key === "url" && badUrl && <p className="sm bad" role="alert" style={{ marginTop: 4 }}>Un lien commence par https:// ou http://.</p>}
        </div>
      ))}
      <div className="row" style={{ marginTop: 24 }}>
        <span className="grow" />
        <button className="btn ghost" onClick={onClose}>Annuler</button>
        <button className="btn pri" onClick={save} disabled={busy || badUrl}>Enregistrer</button>
      </div>
    </Dialog>
  );
}

/** Les entrées du menu d'un document, et la boîte de dialogue ouverte par l'une d'elles. */
export function useDocumentActions(ws: number, onDeleted?: (id: number) => void) {
  const guest = useGuest();
  const role = useWorkspaceList().data?.find((w) => w.id === ws)?.role;
  const edit = useEditDocument(ws);
  const del = useDeleteDocument(ws);
  const resume = useResumeDocument(ws);
  const access = useSetAccess(ws);
  const [open, setOpen] = useState<{ kind: "rename" | "reference" | "delete"; doc: V2DocumentInfo } | null>(null);
  const failed = (text: string) => (e: unknown) => void toast.error(messageOf(e, text));

  const canEdit = (d: V2DocumentInfo) => !!d.can_edit && !guest;
  /** Reprendre une lecture n'efface rien : tout membre qui peut ajouter des documents le peut. */
  const canRead = (d: V2DocumentInfo) => canResume(d) && !guest && role !== "viewer";

  const read = (d: V2DocumentInfo) =>
    resume.mutate(d.id, { onSuccess: () => toast.success("La lecture reprend."), onError: failed("La lecture n'a pas pu reprendre.") });

  const items = (d: V2DocumentInfo): (MenuItem | "sep")[] => {
    const out: (MenuItem | "sep")[] = [{ label: d.file_type === "pdf" ? "Ouvrir le PDF" : "Ouvrir l'image", icon: ExternalLink, onSelect: () => window.open(pdfUrl(d.id), "_blank", "noopener") }];
    if (canRead(d)) out.push({ label: "Reprendre la lecture", icon: RotateCcw, onSelect: () => read(d) });
    if (!canEdit(d)) return out;
    const restricted = d.access === "restricted";
    out.push({ label: "Renommer", icon: Pencil, onSelect: () => setOpen({ kind: "rename", doc: d }) });
    if (!d.example) out.push({ label: "Modifier les références", icon: Quote, onSelect: () => setOpen({ kind: "reference", doc: d }) });
    out.push(
      {
        label: restricted ? "Ouvrir à tout l'espace" : "Restreindre l'accès",
        desc: restricted ? "Tous les membres pourront le lire" : "À vous et aux propriétaires de l'espace",
        icon: restricted ? LockOpen : Lock,
        onSelect: () =>
          access.mutate({ id: d.id, access: restricted ? "workspace" : "restricted", user_ids: [] }, {
            onSuccess: () => toast.success(restricted ? "Tout l'espace peut lire ce document." : "Accès restreint."),
            onError: failed("L'accès n'a pas pu être modifié."),
          }),
      },
      "sep",
      { label: "Supprimer", icon: Trash2, danger: true, onSelect: () => setOpen({ kind: "delete", doc: d }) },
    );
    return out;
  };

  const close = () => setOpen(null);
  const dialogs = !open ? null : open.kind === "rename" ? (
    <PromptDialog
      title="Renommer le document"
      label="Nom"
      help="Ce nom apparaît dans les réponses et les sources. Le fichier ne change pas."
      initial={open.doc.display_name}
      action="Renommer"
      onClose={close}
      onSubmit={(display_name) => edit.mutateAsync({ id: open.doc.id, display_name }).catch(failed("Le document n'a pas pu être renommé."))}
    />
  ) : open.kind === "reference" ? (
    <ReferenceDialog doc={open.doc} onClose={close} onSave={(r) => edit.mutateAsync({ id: open.doc.id, ...r })} />
  ) : (
    <ConfirmDialog
      title="Supprimer ce document ?"
      body={`« ${open.doc.display_name} » ne servira plus aux réponses. Cette action est définitive.`}
      action="Supprimer"
      onClose={close}
      onConfirm={() =>
        del.mutate(open.doc.id, {
          onSuccess: () => (toast.success("Document supprimé."), onDeleted?.(open.doc.id)),
          onError: failed("Le document n'a pas pu être supprimé."),
        })
      }
    />
  );
  return { items, dialogs, canRead, read };
}
