/** Deux boutons de la zone de question : le modèle qui répond et les documents où chercher. */
import { useState } from "react";
import { ChevronDown, Cpu, Files, Search } from "lucide-react";
import { useChoices, useChosenDocuments } from "./choices";
import { usable, useDocuments, useModels } from "./data";
import { count, duration } from "./text";
import { Floating, Ic, MenuButton } from "./ui";

export function ModelMenu({ up }: { up?: boolean }) {
  const models = useModels().data?.models ?? [];
  const { model, setModel } = useChoices();
  const current = models.find((m) => m.id === model);
  return (
    <MenuButton
      className="btn ghost opt"
      label="Modèle"
      header="Modèle"
      width={320}
      up={up}
      items={[
        { label: "Automatique", desc: "Passe au modèle suivant si l'un ne répond pas", on: !current, onSelect: () => setModel("") },
        ...models.map((m) => ({
          label: m.label,
          desc: m.failed_seconds == null ? undefined : `N'a pas répondu il y a ${duration(m.failed_seconds * 1000)}`,
          on: m.id === current?.id,
          onSelect: () => setModel(m.id),
        })),
      ]}
    >
      <Ic icon={Cpu} />
      <span className="lb">{current?.label ?? "Automatique"}</span>
      <Ic icon={ChevronDown} />
    </MenuButton>
  );
}

export function DocumentPicker({ ws, up }: { ws: number; up?: boolean }) {
  const [el, setEl] = useState<HTMLElement | null>(null);
  const [q, setQ] = useState("");
  const all = (useDocuments(ws).data ?? []).filter(usable);
  const stored = useChosenDocuments(ws);
  const setDocuments = useChoices((s) => s.setDocuments);
  const chosen = stored.filter((id) => all.some((d) => d.id === id)); // un document supprimé sort du choix
  if (!all.length) return null;
  const list = all.filter((d) => d.display_name.toLowerCase().includes(q.trim().toLowerCase()));
  const toggle = (id: number) => setDocuments(ws, chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id]);
  const label = chosen.length ? count(chosen.length, "document") : "Tous les documents";
  return (
    <>
      <button className="btn ghost opt" aria-haspopup="dialog" aria-expanded={!!el} title="Documents où chercher" aria-label={`Documents où chercher : ${label}`} onClick={(e) => setEl(el ? null : e.currentTarget)}>
        <Ic icon={Files} />
        <span className="lb">{label}</span>
        {chosen.length > 0 && <span className="nb" aria-hidden>{chosen.length}</span>}
        <Ic icon={ChevronDown} />
      </button>
      {el && (
        <Floating anchor={el} onClose={() => setEl(null)} up={up} width={380} role="dialog" aria-label="Documents où chercher">
          <div className="mhd">Chercher dans</div>
          {all.length > 6 && (
            <label className="search pick">
              <Ic icon={Search} />
              <input autoFocus aria-label="Filtrer les documents" placeholder="Filtrer" value={q} onChange={(e) => setQ(e.target.value)} />
            </label>
          )}
          <label className="mi pickrow">
            <input type="checkbox" checked={!chosen.length} onChange={() => setDocuments(ws, [])} />
            Tous les documents
          </label>
          <div className="picklist">
            {list.map((d) => (
              <label key={d.id} className="mi pickrow">
                <input type="checkbox" checked={chosen.includes(d.id)} onChange={() => toggle(d.id)} />
                <span>{d.display_name}</span>
              </label>
            ))}
            {!list.length && <p className="cap" style={{ padding: 8 }}>Aucun document ne correspond.</p>}
          </div>
        </Floating>
      )}
    </>
  );
}
