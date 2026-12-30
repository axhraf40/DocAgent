/**
 * Catalogue : les compétences et les connecteurs du site, examinés par
 * l'administrateur.
 *
 * - Compétences : installées dans l'espace en deux clics, jamais mises à jour
 *   sans montrer ce qui change.
 * - Connecteurs : un propriétaire ajoute un serveur MCP avec la clé de son
 *   espace ; ses outils sont d'abord désactivés.
 * - À examiner (administrateur) : les compétences envoyées, avec les contrôles
 *   et les changements ; les connecteurs du registre MCP public, que personne
 *   n'a examinés, sont ajoutés après la lecture de leurs vrais outils.
 */
import { useState } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import {
  AlertTriangle, ArrowUpCircle, Check, Download, Globe, PackageCheck, Plug, Plus, Search, ShieldAlert, Store,
} from "lucide-react";
import { toast } from "sonner";
import { ApiError } from "@/lib/api";
import {
  type CatalogSkill, type CatalogVersion, type Change, type Connector, type ConnectorIn, type Installed, type Probe,
  type RegistryEntry, probeConnector, serverNameFrom, useAddConnector, useApplyUpdate, useCatalogItem,
  useCatalogSkills, useConnectors, useInstallConnector, useInstallSkill, useInstalled, useRegistry, useReview,
  useSubmissions, useTakedown, useUpdatePreview, useVersion,
} from "./catalog";
import { useCanEdit, useMcp } from "./data";
import { LocalAddress, SERVER_NAME_RE, flagText } from "./Tools";
import { Dialog, Ic, PromptDialog } from "./ui";
import { dayText, plural } from "./usage";

type Tab = "skills" | "connectors" | "review";

const fail = (e: unknown) => toast.error((e as Error).message || "Une erreur est survenue");

export const STATUS_TEXT: Record<string, string> = {
  pending: "En attente d'examen", published: "Publiée", rejected: "Refusée", withdrawn: "Annulée",
};

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

export function MarketplacePage({ ws }: { ws: number }) {
  // ?tab= : une notification ouvre l'onglet concerné (« mine » : les envois, sur l'onglet Compétences)
  const [sp, setSp] = useSearchParams();
  const setTab = (t: Tab) => setSp({ tab: t }, { replace: true });
  const skills = useCatalogSkills(ws, "");
  const admin = !!skills.data?.is_admin;
  const asked = sp.get("tab");
  const tab: Tab = asked === "connectors" || (asked === "review" && (admin || skills.isLoading)) ? asked : "skills";
  const pending = useSubmissions("all", "pending", admin);
  const waiting = pending.data?.length ?? 0;

  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col">
          <div className="row" style={{ gap: 8 }}>
            <h1 className="ph1">Catalogue</h1>
          </div>
          <p className="t2" style={{ marginTop: 4 }}>
            Les compétences et les connecteurs examinés par l'administrateur. Une fois installés dans cet espace, ils sont à
            vous&nbsp;: vous pouvez les désactiver ou les modifier, et rien n'est mis à jour sans vous.
          </p>
          <div className="stabs" role="tablist" aria-label="Catalogue" style={{ margin: "16px 0 0" }}>
            <button role="tab" aria-selected={tab === "skills"} className={`stab ${tab === "skills" ? "on" : ""}`}
              onClick={() => setTab("skills")}>Compétences</button>
            <button role="tab" aria-selected={tab === "connectors"} className={`stab ${tab === "connectors" ? "on" : ""}`}
              onClick={() => setTab("connectors")}>Connecteurs</button>
            {admin && (
              <button role="tab" aria-selected={tab === "review"} className={`stab ${tab === "review" ? "on" : ""}`}
                onClick={() => setTab("review")}>À examiner{waiting ? <span className="count">{waiting}</span> : null}</button>
            )}
          </div>
          {tab === "skills" && <SkillsTab ws={ws} />}
          {tab === "connectors" && <ConnectorsTab ws={ws} />}
          {tab === "review" && admin && <ReviewTab ws={ws} />}
        </div>
      </div>
    </main>
  );
}

// ---------------------------------------------------------------------------
// Compétences
// ---------------------------------------------------------------------------

function SkillsTab({ ws }: { ws: number }) {
  const [q, setQ] = useState("");
  const list = useCatalogSkills(ws, q.trim());
  const installed = useInstalled(ws);
  const install = useInstallSkill(ws);
  const canEdit = useCanEdit(ws);
  const [open, setOpen] = useState<number | null>(null);
  const [updating, setUpdating] = useState<number | null>(null);
  const mine = useSubmissions("mine");
  const items = list.data?.items ?? [];
  const notListed = (installed.data ?? []).filter((x) => x.taken_down);

  const doInstall = (it: CatalogSkill) =>
    install.mutate(it.id, {
      onSuccess: () => toast.success(`/${it.name} ajoutée à cet espace`),
      onError: fail,
    });

  return (
    <>
      <div className="search max-w-full" style={{ marginTop: 16 }}>
        <Ic icon={Search} className="t3" />
        <input className="min-w-0" aria-label="Rechercher une compétence" placeholder="Rechercher une compétence" value={q}
          onChange={(e) => setQ(e.target.value)} />
      </div>
      {!canEdit && <p className="cap" style={{ marginTop: 12 }}>Seuls les éditeurs et les propriétaires de l'espace peuvent installer une compétence.</p>}
      {list.isLoading && <div className="sk" style={{ height: 96, marginTop: 16 }} />}
      {list.isError && <div className="notice err" style={{ marginTop: 16 }}>Le catalogue n'a pas pu être chargé.</div>}
      {list.isSuccess && items.length === 0 && (
        <div className="empty" style={{ marginTop: 16 }}>
          {q.trim() ? "Aucune compétence ne correspond." : "Le catalogue ne contient aucune compétence. Les éditeurs peuvent en envoyer une depuis la page Compétences."}
        </div>
      )}
      {items.length > 0 && (
        <ul className="plist" aria-label="Compétences du catalogue" style={{ marginTop: 16 }}>
          {items.map((it) => (
            <li key={it.id}>
              <button className="pmain" onClick={() => setOpen(it.id)} title="Détails">
                <span className="tt mono">/{it.name}</span>
                <span className="t2 clamp2">{it.description}</span>
                <span className="cap">
                  {[`v${it.number}`, it.published_at ? `publiée ${dayText(it.published_at)}` : null,
                    plural(it.installs, "espace"),
                    it.file_names.length ? plural(it.file_names.length, "fichier") : null,
                  ].filter(Boolean).join(" · ")}
                </span>
              </button>
              {(canEdit || it.installed) && <InstallButton it={it} busy={install.isPending && install.variables === it.id}
                onInstall={() => doInstall(it)} onUpdate={() => setUpdating(it.installed!.skill_id)} />}
            </li>
          ))}
        </ul>
      )}

      {notListed.length > 0 && (
        <>
          <h2 className="ph2"><Ic icon={AlertTriangle} className="t3 inline" />Retirées du catalogue</h2>
          <ul className="plist" aria-label="Compétences retirées">
            {notListed.map((x) => (
              <li key={x.skill_id}>
                <div className="pmain">
                  <span className="tt mono">/{x.skill_name}</span>
                  <span className="t2">Retirée par l'administrateur&nbsp;: {x.takedown_reason || "sans explication"}.</span>
                  <span className="cap">Toujours installée ici, {x.enabled ? "active" : "désactivée"}. Désactivez-la ou supprimez-la depuis la page Compétences.</span>
                </div>
              </li>
            ))}
          </ul>
        </>
      )}

      {(mine.data?.length ?? 0) > 0 && (
        <>
          <h2 className="ph2">Vos envois</h2>
          <ul className="plist" aria-label="Vos envois">
            {mine.data!.map((v) => (
              <li key={v.id}>
                <div className="pmain">
                  <span className="tt mono">/{v.name} · v{v.number}</span>
                  <span className={`cap st-${v.status}`}>{STATUS_TEXT[v.status]}{v.submitted_at ? ` · envoyée ${dayText(v.submitted_at)}` : ""}</span>
                  {v.review_note && v.status === "rejected" && <span className="t2">Réponse&nbsp;: {v.review_note}</span>}
                </div>
              </li>
            ))}
          </ul>
        </>
      )}

      {open && <ItemDialog id={open} ws={ws} installed={!!items.find((x) => x.id === open)?.installed}
        onClose={() => setOpen(null)} />}
      {updating && <UpdateDialog ws={ws} skill={updating} onClose={() => setUpdating(null)} />}
    </>
  );
}

export function InstallButton({ it, busy, onInstall, onUpdate }: {
  it: CatalogSkill; busy: boolean; onInstall: () => void; onUpdate: () => void;
}) {
  const st = it.installed;
  if (!st) {
    return (
      <button className="btn sec" disabled={busy} onClick={onInstall} aria-label={`Installer ${it.name}`}>
        <Ic icon={Download} />{busy ? "Installation…" : "Installer"}
      </button>
    );
  }
  if (st.update_available && st.can_edit !== false) {
    return (
      <button className="btn pri" onClick={onUpdate} aria-label={`Mettre à jour ${it.name}`}>
        <Ic icon={ArrowUpCircle} />Passer à la v{it.number}
      </button>
    );
  }
  return (
    <span className="cap row" style={{ gap: 4 }} title={st.modified ? "Installée, modifiée dans cet espace" : "Installée"}>
      <Ic icon={Check} />{st.modified ? "Installée (modifiée ici)" : "Installée"}
    </span>
  );
}

export function ItemDialog({ id, ws, installed, onClose }: {
  id: number; ws: number; installed: boolean; onClose: () => void;
}) {
  const item = useCatalogItem(id);
  const p = item.data?.published;
  const install = useInstallSkill(ws);
  const canEdit = useCanEdit(ws);
  return (
    <Dialog title={item.data ? `/${item.data.name}` : "Compétence"} onClose={onClose}>
      {item.isLoading && <div className="sk" style={{ height: 120 }} />}
      {p && (
        <>
          <p className="t2">{p.description}</p>
          <p className="cap" style={{ margin: "8px 0" }}>
            v{p.number}{p.reviewed_at ? ` · publiée ${dayText(p.reviewed_at)}` : ""} · {plural(item.data!.installs, "espace")}
            {p.note ? ` · ${p.note}` : ""}
          </p>
          <pre className="mcode" aria-label="SKILL.md" style={{ maxHeight: 320, overflow: "auto" }}>{p.skill_md}</pre>
          {(p.file_names?.length ?? 0) > 0 && <p className="cap">Fichiers&nbsp;: {p.file_names!.join(", ")}</p>}
          <div className="row" style={{ justifyContent: "flex-end", gap: 8, marginTop: 16 }}>
            <button className="btn sec" onClick={onClose}>Fermer</button>
            {installed ? <span className="cap row" style={{ gap: 4 }}><Ic icon={Check} />Installée dans cet espace</span> : canEdit && (
              <button className="btn pri" disabled={install.isPending} onClick={() => install.mutate(id, {
                onSuccess: () => { toast.success(`/${item.data!.name} ajoutée à cet espace`); onClose(); },
                onError: fail,
              })}><Ic icon={Download} />Installer</button>
            )}
          </div>
        </>
      )}
    </Dialog>
  );
}

const CHANGE: Record<Change["change"], string> = { added: "ajouté", removed: "retiré", changed: "modifié" };

export function Diff({ changes, label }: { changes: Change[]; label: string }) {
  if (changes.length === 0) return <p className="cap">Aucun changement.</p>;
  return (
    <div aria-label={label}>
      {changes.map((c) => (
        <details key={c.path} open={c.path === "SKILL.md"} className="diff">
          <summary className="mono">{c.path} <span className="cap">({CHANGE[c.change] ?? c.change})</span></summary>
          <pre className="mcode">
            {c.diff.split("\n").map((line, i) => (
              <span key={i} className={line.startsWith("+") && !line.startsWith("+++") ? "add"
                : line.startsWith("-") && !line.startsWith("---") ? "del" : ""}>{line}{"\n"}</span>
            ))}
          </pre>
        </details>
      ))}
    </div>
  );
}

export function UpdateDialog({ ws, skill, onClose }: { ws: number; skill: number; onClose: () => void }) {
  const prev = useUpdatePreview(ws, skill);
  const apply = useApplyUpdate(ws);
  const d = prev.data;
  const go = (overwrite: boolean) => {
    if (!d?.latest) return;
    apply.mutate({ skill, version_id: d.latest.version_id, overwrite }, {
      onSuccess: () => { toast.success(`Mise à jour vers la v${d.latest!.number}`); onClose(); },
      onError: (e) => {
        // l'aperçu se recharge et montre alors la version la plus récente
        if (e instanceof ApiError && (e.data as { code?: string } | undefined)?.code === "stale") {
          toast.error("Une version plus récente vient d'être publiée. Lisez-la d'abord.");
        } else fail(e);
      },
    });
  };
  return (
    <Dialog title="Mettre à jour la compétence" onClose={onClose}>
      {prev.isLoading && <div className="sk" style={{ height: 120 }} />}
      {d && d.taken_down && <div className="notice err">Cette compétence a été retirée&nbsp;: {d.takedown_reason}</div>}
      {d && d.latest && (
        <>
          <p className="t2">
            v{d.version ?? "?"} → v{d.latest.number}{d.latest.note ? `\u00a0: ${d.latest.note}` : ""}. Lisez ce qui change&nbsp;: l'assistant
            suivra le nouveau texte dès la mise à jour.
          </p>
          <Diff changes={d.changes} label="Ce qui change" />
          {d.modified && (
            <div className="notice" style={{ marginTop: 12 }}>
              <Ic icon={AlertTriangle} /> Cet espace a modifié sa copie. La mise à jour remplace ces changements&nbsp;:
              <Diff changes={d.local_changes} label="Vos changements" />
            </div>
          )}
          <div className="row" style={{ justifyContent: "flex-end", gap: 8, marginTop: 16 }}>
            <button className="btn sec" onClick={onClose}>Plus tard</button>
            <button className="btn pri" disabled={apply.isPending} onClick={() => go(d.modified)}>
              {d.modified ? "Remplacer mes changements" : `Passer à la v${d.latest.number}`}
            </button>
          </div>
        </>
      )}
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// Connecteurs
// ---------------------------------------------------------------------------

function ConnectorsTab({ ws }: { ws: number }) {
  const list = useConnectors(ws);
  const mcp = useMcp(ws);
  const nav = useNavigate();
  const owner = !!mcp.data?.can_manage;
  const admin = !!list.data?.is_admin;
  const [installing, setInstalling] = useState<Connector | null>(null);
  const [adding, setAdding] = useState<Partial<ConnectorIn> | null>(null);
  const [fromRegistry, setFromRegistry] = useState(false);
  const takedown = useTakedown(ws);
  const [removing, setRemoving] = useState<Connector | null>(null);
  const items = list.data?.connectors ?? [];

  return (
    <>
      {admin && (
        <div className="row flex-wrap" style={{ gap: 8, marginTop: 16 }}>
          <span className="grow" />
          {list.data?.registry && (
            <button className="btn sec" onClick={() => setFromRegistry(true)}><Ic icon={Globe} />Registre MCP</button>
          )}
          <button className="btn pri" onClick={() => setAdding({})}><Ic icon={Plus} />Ajouter un connecteur</button>
        </div>
      )}
      {!owner && mcp.isSuccess && (
        <p className="cap" style={{ marginTop: 12 }}>Seuls les propriétaires de l'espace peuvent ajouter des connecteurs.</p>
      )}
      {list.isLoading && <div className="sk" style={{ height: 96, marginTop: 16 }} />}
      {list.isError && <div className="notice err" style={{ marginTop: 16 }}>Les connecteurs n'ont pas pu être chargés.</div>}
      {list.isSuccess && items.length === 0 && (
        <div className="empty" style={{ marginTop: 16 }}>
          Le catalogue ne contient aucun connecteur.{admin ? " Ajoutez-en un par son adresse ou depuis le registre MCP." : ""}
        </div>
      )}
      {items.length > 0 && (
        <ul className="plist" aria-label="Connecteurs du catalogue" style={{ marginTop: 16 }}>
          {items.map((c) => (
            <li key={c.id} className={`max-sm:flex-wrap max-sm:pb-3! ${c.taken_down ? "off" : ""}`}>
              <div className="pmain max-sm:basis-full!">
                <span className="tt">{c.title} <span className="cap mono">{c.name}</span></span>
                {c.description && c.description !== c.title && <span className="t2 clamp2">{c.description}</span>}
                <span className="cap">
                  {[c.host, plural(c.tools.length, "outil"),
                    c.auth_required ? `clé ${c.auth_header || "à fournir"}` : "sans clé",
                    c.source === "registry" ? `vient du registre (${c.registry_name})` : null,
                    plural(c.installs, "espace"),
                    c.taken_down ? `retiré\u00a0: ${c.takedown_reason}` : null,
                  ].filter(Boolean).join(" · ")}
                </span>
                {c.tools.some((t) => t.flags.length) && (
                  <span className="cap warn"><Ic icon={ShieldAlert} /> Certains outils donnaient des ordres à l'assistant lors de la vérification</span>
                )}
              </div>
              {c.installed ? (
                <button className="btn sec max-sm:ml-4" onClick={() => nav(`/w/${ws}/tools`)}><Ic icon={Check} />Ajouté · voir les outils</button>
              ) : owner && !c.taken_down ? (
                <button className="btn sec max-sm:ml-4" aria-label={`Ajouter ${c.title}`} onClick={() => setInstalling(c)}><Ic icon={Plug} />Ajouter</button>
              ) : null}
              {admin && (
                <button className="btn ghost" onClick={() => (c.taken_down
                  ? takedown.mutate({ kind: "connectors", id: c.id, reason: null }, { onError: fail })
                  : setRemoving(c))}>{c.taken_down ? "Rétablir" : "Retirer"}</button>
              )}
            </li>
          ))}
        </ul>
      )}
      {installing && <InstallConnectorDialog ws={ws} c={installing} onClose={() => setInstalling(null)}
        onDone={() => nav(`/w/${ws}/tools`)} />}
      {fromRegistry && <RegistryDialog onClose={() => setFromRegistry(false)}
        onPick={(e) => { setFromRegistry(false); setAdding(fromEntry(e)); }} />}
      {adding && <AddConnectorDialog ws={ws} initial={adding} onClose={() => setAdding(null)} />}
      {removing && (
        <PromptDialog title={`Retirer ${removing.title}\u00a0?`} label="Pourquoi&nbsp;? Les espaces qui l'ont ajouté verront ce texte."
          action="Retirer" onClose={() => setRemoving(null)}
          onSubmit={(reason) => takedown.mutate({ kind: "connectors", id: removing.id, reason },
            { onSuccess: () => toast("Connecteur retiré"), onError: fail })} />
      )}
    </>
  );
}

export function fromEntry(e: RegistryEntry): Partial<ConnectorIn> {
  const header = e.headers.find((h) => h.required) ?? e.headers[0];
  return {
    name: serverNameFrom(e.name), title: e.title || e.name, description: e.description, url: e.url,
    auth_header: header?.name ?? null, auth_required: !!header?.required, auth_description: header?.description || null,
    registry_name: e.name, registry_version: e.version,
  };
}

export function InstallConnectorDialog({ ws, c, onClose, onDone }: {
  ws: number; c: Connector; onClose: () => void; onDone: () => void;
}) {
  const install = useInstallConnector(ws);
  const [name, setName] = useState(c.name);
  const [key, setKey] = useState("");
  const okName = SERVER_NAME_RE.test(name);
  const ready = okName && (!c.auth_required || key.trim().length > 0);
  const submit = () => {
    if (!ready || install.isPending) return;
    install.mutate({ id: c.id, name, auth_value: key.trim() || undefined }, {
      onSuccess: (r) => {
        const added = r.catalog?.tools_added_since_check ?? [];
        toast.success(`${c.title} ajouté. Ses outils sont désactivés tant que vous ne les avez pas lus.`);
        if (added.length) toast.warning(`Nouveaux depuis la vérification\u00a0: ${added.join(", ")}`);
        onClose();
        onDone();
      },
      onError: fail,
    });
  };
  return (
    <Dialog title={`Ajouter ${c.title}`} onClose={onClose}>
      <p className="t2" style={{ marginBottom: 12 }}>
        DocAgent se connecte à <span className="mono">{c.host}</span> et liste ses outils. Ils sont tous désactivés au départ&nbsp;; vous
        choisissez ensuite ceux que l'assistant peut utiliser, sur la page Outils connectés.
      </p>
      <label className="flab" htmlFor="ci-name">Nom</label>
      <input id="ci-name" className="input mono" value={name} onChange={(e) => setName(e.target.value.toLowerCase())} />
      {!okName && <p className="cap err">2 à 24 lettres minuscules, chiffres ou _, en commençant par une lettre.</p>}
      {c.auth_required && (
        <>
          <label className="flab" htmlFor="ci-key" style={{ marginTop: 12 }}>{c.auth_header || "Authorization"}</label>
          <input id="ci-key" className="input mono" type="password" autoComplete="off" value={key}
            placeholder={c.auth_header === "Authorization" ? "Bearer …" : ""} onChange={(e) => setKey(e.target.value)} />
          {c.auth_description && <p className="cap">{c.auth_description}</p>}
          <p className="cap">Gardée pour cet espace seulement, et jamais réaffichée.</p>
        </>
      )}
      <div className="row" style={{ justifyContent: "flex-end", gap: 8, marginTop: 16 }}>
        <button className="btn sec" onClick={onClose}>Annuler</button>
        <button className="btn pri" disabled={!ready || install.isPending} onClick={submit}>
          {install.isPending ? "Connexion…" : "Ajouter"}
        </button>
      </div>
    </Dialog>
  );
}

export function RegistryDialog({ onClose, onPick }: { onClose: () => void; onPick: (e: RegistryEntry) => void }) {
  const [q, setQ] = useState("");
  const [sent, setSent] = useState("");
  const res = useRegistry(sent, sent.length > 0);
  return (
    <Dialog title="Registre MCP" onClose={onClose}>
      <div className="notice" role="note">
        <Ic icon={AlertTriangle} /> Ce registre public contient des serveurs que personne n'a examinés. DocAgent vous montre leurs
        outils avant tout ajout&nbsp;: lisez-les d'abord.
      </div>
      <form className="row" style={{ gap: 8, marginTop: 12 }} onSubmit={(e) => { e.preventDefault(); setSent(q.trim()); }}>
        <input className="input grow min-w-0" aria-label="Rechercher dans le registre" placeholder="Ex.&nbsp;: pubmed, github, notion"
          value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn sec" type="submit" disabled={!q.trim()}><Ic icon={Search} />Rechercher</button>
      </form>
      {res.isFetching && <div className="sk" style={{ height: 80, marginTop: 12 }} />}
      {res.isError && <div className="notice err" style={{ marginTop: 12 }}>{(res.error as Error).message}</div>}
      {res.data && !res.isFetching && (
        <>
          <p className="cap" style={{ marginTop: 8 }}>
            {plural(res.data.entries.length, "serveur compatible", "serveurs compatibles")}{res.data.complete ? "" : " (premiers résultats seulement\u00a0; précisez la recherche)"}.
          </p>
          <ul className="plist" aria-label="Résultats du registre" style={{ maxHeight: 360, overflow: "auto" }}>
            {res.data.entries.map((e) => (
              <li key={e.name}>
                <div className="pmain">
                  <span className="tt">{e.title || e.name} <span className="cap mono">{e.title ? `${e.name} · ` : ""}v{e.version}</span></span>
                  <span className="t2 clamp2">{e.description}</span>
                  <span className="cap">
                    {new URL(e.url).hostname} · Non examiné
                    {e.headers.length ? ` · clé ${e.headers.filter((h) => h.required).map((h) => h.name).join(", ") || "facultative"}` : ""}
                  </span>
                </div>
                {e.installable ? (
                  <button className="btn sec" onClick={() => onPick(e)}>Vérifier</button>
                ) : (
                  <span className="cap" title="DocAgent envoie une seule clé par serveur">Demande plusieurs clés</span>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </Dialog>
  );
}

export function AddConnectorDialog({ ws, initial, onClose }: {
  ws: number; initial: Partial<ConnectorIn>; onClose: () => void;
}) {
  const add = useAddConnector(ws);
  const [c, setC] = useState<ConnectorIn>({
    name: "", url: "", title: "", description: "", auth_header: "Authorization", auth_required: false, ...initial,
  } as ConnectorIn);
  const [key, setKey] = useState("");
  const [probe, setProbe] = useState<Probe | null>(null);
  const [probing, setProbing] = useState(false);
  const set = (p: Partial<ConnectorIn>) => { setC((x) => ({ ...x, ...p })); setProbe(null); };
  const okName = SERVER_NAME_RE.test(c.name);
  const check = async () => {
    setProbing(true);
    try {
      setProbe(await probeConnector({ url: c.url, auth_header: c.auth_header, auth_value: key || null, ...(c.allow_local && { allow_local: true }) }));
    } catch (e) {
      fail(e);
    } finally {
      setProbing(false);
    }
  };
  const save = () =>
    add.mutate({ ...c, auth_value: key || null }, {
      onSuccess: () => { toast.success(`${c.title || c.name} est dans le catalogue`); onClose(); },
      onError: fail,
    });
  return (
    <Dialog title={initial.registry_name ? "Ajouter depuis le registre" : "Ajouter un connecteur"} onClose={onClose}>
      {initial.registry_name && (
        <p className="cap" style={{ marginBottom: 8 }}>
          {initial.registry_name} v{initial.registry_version} · Non examiné&nbsp;: vérifiez ses outils avant de l'ajouter.
        </p>
      )}
      <label className="flab" htmlFor="ac-url">Adresse</label>
      <input id="ac-url" className="input mono" value={c.url} placeholder="https://agenda.exemple.fr/mcp"
        onChange={(e) => set({ url: e.target.value })} />
      <LocalAddress checked={!!c.allow_local} onChange={(on) => set({ allow_local: on })} />
      <div className="row" style={{ gap: 12, marginTop: 12 }}>
        <div className="grow">
          <label className="flab" htmlFor="ac-name">Nom</label>
          <input id="ac-name" className="input mono" value={c.name} onChange={(e) => set({ name: e.target.value.toLowerCase() })} />
        </div>
        <div className="grow">
          <label className="flab" htmlFor="ac-title">Titre</label>
          <input id="ac-title" className="input" value={c.title} onChange={(e) => set({ title: e.target.value })} />
        </div>
      </div>
      {!okName && c.name && <p className="cap err">2 à 24 lettres minuscules, chiffres ou _, en commençant par une lettre.</p>}
      <label className="flab" htmlFor="ac-desc" style={{ marginTop: 12 }}>Description</label>
      <textarea id="ac-desc" className="input" rows={2} value={c.description} onChange={(e) => set({ description: e.target.value })} />
      <label className="row" style={{ gap: 8, marginTop: 12 }}>
        <input type="checkbox" checked={!!c.auth_required} onChange={(e) => set({ auth_required: e.target.checked })} />
        Chaque espace doit fournir une clé
      </label>
      {c.auth_required && (
        <div className="row" style={{ gap: 12, marginTop: 8 }}>
          <div className="grow">
            <label className="flab" htmlFor="ac-header">En-tête</label>
            <input id="ac-header" className="input mono" value={c.auth_header ?? ""} onChange={(e) => set({ auth_header: e.target.value })} />
          </div>
          <div className="grow">
            <label className="flab" htmlFor="ac-key">Clé d'essai (utilisée une fois, non gardée)</label>
            <input id="ac-key" className="input mono" type="password" autoComplete="off" value={key}
              onChange={(e) => { setKey(e.target.value); setProbe(null); }} />
          </div>
        </div>
      )}
      {probe && (
        <div style={{ marginTop: 12 }} aria-label="Outils trouvés">
          <p className="cap">{probe.server_name ?? "Le serveur"} propose {plural(probe.tools.length, "outil")}&nbsp;:</p>
          <ul className="tlist">
            {probe.tools.map((t) => (
              <li key={t.name}>
                <span className="mono">{t.name}</span> <span className="t2">{t.description}</span>
                {t.flags.length > 0 && <span className="cap warn"> <Ic icon={ShieldAlert} /> {t.flags.map(flagText).join("\u00a0; ")}</span>}
              </li>
            ))}
          </ul>
        </div>
      )}
      <div className="row" style={{ justifyContent: "flex-end", gap: 8, marginTop: 16 }}>
        <button className="btn sec" onClick={onClose}>Annuler</button>
        {!probe ? (
          <button className="btn pri" disabled={!c.url || probing} onClick={check}>
            <Ic icon={PackageCheck} />{probing ? "Vérification…" : "Vérifier le serveur"}
          </button>
        ) : (
          <button className="btn pri" disabled={!okName || add.isPending} onClick={save}>Ajouter au catalogue</button>
        )}
      </div>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// Examen (administrateur)
// ---------------------------------------------------------------------------

function ReviewTab({ ws }: { ws: number }) {
  const queue = useSubmissions("all", "pending");
  const [open, setOpen] = useState<number | null>(null);
  const items = queue.data ?? [];
  return (
    <>
      <p className="t2" style={{ marginTop: 16 }}>
        Les compétences envoyées pour le catalogue. Une fois publiées, tous les espaces peuvent les installer&nbsp;: lisez les
        consignes que recevra l'assistant. Une version qui échoue aux contrôles ne peut pas être publiée.
      </p>
      {queue.isLoading && <div className="sk" style={{ height: 96, marginTop: 16 }} />}
      {queue.isError && <div className="notice err" style={{ marginTop: 16 }}>Les envois n'ont pas pu être chargés.</div>}
      {queue.isSuccess && items.length === 0 && <div className="empty" style={{ marginTop: 16 }}>Rien à examiner.</div>}
      {items.length > 0 && (
        <ul className="plist" aria-label="Compétences à examiner" style={{ marginTop: 16 }}>
          {items.map((v) => (
            <li key={v.id}>
              <button className="pmain" onClick={() => setOpen(v.id)}>
                <span className="tt mono">/{v.name} · v{v.number}</span>
                <span className="t2 clamp2">{v.description}</span>
                <span className="cap">{v.submitted_at ? `envoyée ${dayText(v.submitted_at)}` : ""}{v.note ? ` · «\u00a0${v.note}\u00a0»` : ""}</span>
              </button>
              <button className="btn sec" onClick={() => setOpen(v.id)}>Examiner</button>
            </li>
          ))}
        </ul>
      )}
      <TakenDownSkills ws={ws} />
      {open && <ReviewDialog ws={ws} id={open} onClose={() => setOpen(null)} />}
    </>
  );
}

function TakenDownSkills({ ws }: { ws: number }) {
  const published = useSubmissions("all", "published");
  const takedown = useTakedown(ws);
  const [removing, setRemoving] = useState<CatalogVersion | null>(null);
  const latest = (published.data ?? []).filter((v) => v.is_published);
  if (latest.length === 0) return null;
  return (
    <>
      <h2 className="ph2"><Ic icon={Store} className="t3 inline" />Publiées</h2>
      <ul className="plist" aria-label="Compétences publiées">
        {latest.map((v) => (
          <li key={v.id} className={v.taken_down ? "off" : ""}>
            <div className="pmain">
              <span className="tt mono">/{v.name} · v{v.number}</span>
              <span className="cap">{v.taken_down ? "Retirée" : "Dans le catalogue"}</span>
            </div>
            <button className="btn ghost" onClick={() => (v.taken_down
              ? takedown.mutate({ kind: "skills", id: v.item_id, reason: null }, { onError: fail })
              : setRemoving(v))}>{v.taken_down ? "Rétablir" : "Retirer"}</button>
          </li>
        ))}
      </ul>
      {removing && (
        <PromptDialog title={`Retirer /${removing.name}\u00a0?`} label="Pourquoi&nbsp;? Les espaces qui l'ont installée verront ce texte."
          action="Retirer" onClose={() => setRemoving(null)}
          onSubmit={(reason) => takedown.mutate({ kind: "skills", id: removing.item_id, reason },
            { onSuccess: () => toast("Compétence retirée"), onError: fail })} />
      )}
    </>
  );
}

export function ReviewDialog({ ws, id, onClose }: { ws: number; id: number; onClose: () => void }) {
  const v = useVersion(id);
  const review = useReview(ws);
  const [rejecting, setRejecting] = useState(false);
  const d = v.data;
  const blocked = !!d && ((d.checks?.errors.length ?? 0) > 0 || d.hash_ok === false);
  const act = (action: "publish" | "reject", text?: string) =>
    review.mutate({ id, action, text }, {
      onSuccess: () => { toast.success(action === "publish" ? `/${d!.name} v${d!.number} publiée` : "Compétence refusée"); onClose(); },
      onError: fail,
    });
  return (
    <Dialog title={d ? `/${d.name} · v${d.number}` : "Examen"} onClose={onClose}>
      {v.isLoading && <div className="sk" style={{ height: 160 }} />}
      {d && (
        <>
          {d.note && <p className="t2">Message de l'auteur&nbsp;: «&nbsp;{d.note}&nbsp;»</p>}
          {d.checks && d.checks.errors.length > 0 && (
            <div className="notice err" role="alert">
              {d.checks.errors.map((e, i) => <div key={i}>{e.field}&nbsp;: {e.message}</div>)}
            </div>
          )}
          {d.hash_ok === false && <div className="notice err" role="alert">Le contenu enregistré a été modifié depuis son envoi.</div>}
          {d.checks && d.checks.warnings.length > 0 && (
            <div className="notice">{d.checks.warnings.map((w, i) => <div key={i}>{w.message}</div>)}</div>
          )}
          <h3 className="ph3">{d.compared_to ? `Changements depuis la v${d.compared_to}` : "Contenu"}</h3>
          {d.compared_to ? <Diff changes={d.changes ?? []} label="Changements" /> : (
            <pre className="mcode" aria-label="SKILL.md" style={{ maxHeight: 320, overflow: "auto" }}>{d.skill_md}</pre>
          )}
          {d.compared_to == null && (d.file_names?.length ?? 0) > 0 && <Diff changes={(d.changes ?? []).filter((c) => c.path !== "SKILL.md")} label="Fichiers" />}
          <div className="row" style={{ justifyContent: "flex-end", gap: 8, marginTop: 16 }}>
            <button className="btn sec" onClick={() => setRejecting(true)} disabled={d.status !== "pending"}>Refuser</button>
            <button className="btn pri" onClick={() => act("publish")} disabled={blocked || d.status !== "pending" || review.isPending}>
              Publier pour tous les espaces
            </button>
          </div>
        </>
      )}
      {rejecting && (
        <PromptDialog title="Refuser cette version&nbsp;?" label="Pourquoi&nbsp;? L'auteur verra ce texte." action="Refuser"
          onClose={() => setRejecting(false)} onSubmit={(reason) => act("reject", reason)} />
      )}
    </Dialog>
  );
}

export type { Installed };
