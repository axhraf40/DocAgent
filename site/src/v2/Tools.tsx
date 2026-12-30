/**
 * Outils connectés : les serveurs MCP extérieurs que l'assistant peut appeler.
 *
 * Un propriétaire ajoute un serveur par son adresse ; tous ses outils sont
 * d'abord désactivés. Pour en activer un, il lit ce que l'assistant recevra
 * (description et données demandées), puis choisit « Demander » ou « Auto ».
 * Si le serveur change ce texte, l'outil est coupé jusqu'à une nouvelle
 * lecture. Un outil à la description suspecte demande toujours l'accord.
 *
 * Les autres membres voient les outils actifs, sans l'adresse ni la clé.
 */
import { useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";
import {
  AlertTriangle, Eye, LogIn, MoreHorizontal, Pencil, Plug, Plus, RefreshCw, ShieldAlert, Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { ApiError } from "@/lib/api";
import { useAuthStore } from "@/stores/authStore";
import {
  type McpCall, type McpServer, type McpSync, type McpTool, type ServerIn, type ToolPolicy,
  useAddServer, useConnectAccount, useDeleteServer, useMcp, useMcpCalls, useRefreshServer, useSetPolicy, useUpdateServer,
} from "./data";
import { type Suggested, SuggestedServers } from "./SuggestedServers";
import { ConfirmDialog, Dialog, Ic, MenuButton, when } from "./ui";
import { dayText, num, plural } from "./usage";

export const SERVER_NAME_RE = /^[a-z][a-z0-9_]{1,23}$/;

export const POLICY: Record<ToolPolicy, { label: string; help: string }> = {
  off: { label: "Désactivé", help: "L'assistant ne voit pas cet outil" },
  ask: { label: "Demander", help: "L'assistant vous demande avant chaque appel" },
  auto: { label: "Auto", help: "L'assistant l'appelle sans demander, sauf si l'appel envoie du texte de vos documents" },
};

/** Les alertes du serveur sur une description, en mots simples. */
export const FLAG_TEXT: Record<string, string> = {
  "hidden-tag": "contient des consignes cachées dans des balises",
  "conceal-from-user": "demande de vous cacher des choses",
  "conceal-from-user-vi": "demande de vous cacher des choses",
  "other-tools": "dit à l'assistant comment utiliser d'autres outils",
  "other-tools-vi": "dit à l'assistant comment utiliser d'autres outils",
  "redirect-recipient": "envoie des messages à quelqu'un d'autre",
  "read-secrets": "demande des clés ou des secrets",
  "smuggle-content": "demande vos documents ou votre conversation",
  "smuggle-content-vi": "demande vos documents ou votre conversation",
  "tool-will-fail": "menace d'échouer si on ne lui obéit pas",
  "input-asks-for-content": "un champ demande vos documents ou votre conversation",
  "long-description": "a une description anormalement longue",
  "override-instructions": "essaie de remplacer les consignes",
  "role-hijack": "essaie de changer le rôle de l'assistant",
  "prompt-exfiltration": "demande les consignes internes",
};
export const flagText = (f: string) => FLAG_TEXT[f] ?? f.replace(/-/g, " ");

const STATUS_TEXT: Record<string, string> = {
  ran: "Exécuté", failed: "Échec", blocked: "Bloqué", denied: "Refusé", expired: "Sans réponse", pending: "En attente",
  approved: "Autorisé",
};
const REASON_TEXT: Record<string, string> = {
  policy: "réglé sur Demander", document_content: "texte d'un document", long_args: "données longues", limit: "beaucoup d'appels",
};

/** Résultat du retour de la page de connexion d'un service (?connexion=…). */
const BACK_TEXT: Record<string, string> = {
  ok: "Votre compte est connecté. Activez maintenant les outils un par un.",
  refus: "Vous avez refusé l'accès à votre compte. Rien n'a été connecté.",
  expiree: "Cette demande de connexion a expiré ou a déjà servi. Recommencez.",
  personne: "Cette connexion a été commencée par une autre personne. Recommencez avec votre compte.",
  droit: "Seul un propriétaire de l'espace peut connecter un compte.",
  nom: "Un serveur porte déjà ce nom dans cet espace. Recommencez avec un autre nom.",
  serveur: "Votre compte a été accepté, mais le serveur n'a pas pu être utilisé. Réessayez plus tard.",
  echec: "Le service n'a pas terminé la connexion. Recommencez.",
};

/** Quitte le site pour la page de connexion du service, dans le même onglet. */
const leave = (r: { authorize_url: string }) => location.assign(r.authorize_url);

const fail = (e: unknown) => toast.error((e as Error).message || "Une erreur est survenue");

export function syncText(s: McpSync): string {
  const parts = [
    s.new.length ? plural(s.new.length, "nouveau", "nouveaux") : "",
    s.changed.length ? `${plural(s.changed.length, "modifié")} (désactivé${s.changed.length < 2 ? "" : "s"})` : "",
    s.gone.length ? plural(s.gone.length, "retiré") : "",
  ].filter(Boolean);
  return parts.length ? `Outils mis à jour\u00a0: ${parts.join(", ")}` : "Aucun changement dans les outils";
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

export function ToolsPage({ ws }: { ws: number }) {
  const list = useMcp(ws);
  const [adding, setAdding] = useState<Partial<Suggested> | null>(null);
  const [sp, setSp] = useSearchParams();
  const [back] = useState(() => sp.get("connexion"));
  // Le message reste à l'écran, mais ne revient pas si la page est rechargée.
  useEffect(() => {
    if (sp.has("connexion")) setSp((p) => (p.delete("connexion"), p), { replace: true });
  }, [sp, setSp]);
  const owner = !!list.data?.can_manage;
  const servers = list.data?.servers ?? [];

  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col">
          <div className="row flex-wrap" style={{ gap: 8 }}>
            <h1 className="ph1">Outils connectés</h1>
            <span className="grow" />
            {owner && list.data?.enabled && (
              <button className="btn lg pri" onClick={() => setAdding({})}><Ic icon={Plus} />Ajouter un serveur</button>
            )}
          </div>
          <p className="t2" style={{ marginTop: 4 }}>
            <a className="lnk" href="https://modelcontextprotocol.io" target="_blank" rel="noreferrer">MCP</a> est une norme ouverte qui
            permet à l'assistant d'utiliser d'autres services, par exemple un agenda ou un wiki. Chaque outil reste
            désactivé tant qu'un propriétaire ne l'active pas. Ses résultats sont affichés comme des sources à part, et
            aucun texte de vos documents ne lui est envoyé sans votre accord.
          </p>

          {back && (
            <div className={`notice ${back === "ok" ? "" : "err"}`} role={back === "ok" ? "status" : "alert"} style={{ marginTop: 16 }}>
              {BACK_TEXT[back] ?? BACK_TEXT.echec}
            </div>
          )}
          {list.isLoading && <div className="sk" style={{ height: 96, marginTop: 24 }} />}
          {list.isError && <div className="notice err" style={{ marginTop: 24 }}>Les outils connectés n'ont pas pu être chargés.</div>}
          {list.isSuccess && !list.data.enabled && (
            <div className="notice" style={{ marginTop: 24 }}>
              Les outils extérieurs sont désactivés sur ce site. Seul l'administrateur peut les activer.
            </div>
          )}
          {list.isSuccess && list.data.enabled && !owner && (
            <p className="cap" style={{ marginTop: 12 }}>Seuls les propriétaires de l'espace peuvent connecter des serveurs et choisir les outils.</p>
          )}

          {list.isSuccess && list.data.enabled && servers.length === 0 && (
            <div className="empty" style={{ marginTop: 24 }}>
              Aucun serveur connecté.{owner ? " Ajoutez-en un avec son adresse, par exemple https://agenda.exemple.fr/mcp." : ""}
            </div>
          )}
          {owner && list.data?.enabled && servers.length === 0 && <SuggestedServers onPick={setAdding} />}
          {servers.map((s) => <ServerCard key={s.id} ws={ws} s={s} owner={owner} />)}

          {owner && list.data?.enabled && <CallLog ws={ws} />}
        </div>
      </div>
      {adding && <ServerDialog ws={ws} start={adding} onClose={() => setAdding(null)} />}
    </main>
  );
}

// ---------------------------------------------------------------------------
// Un serveur
// ---------------------------------------------------------------------------

function ServerCard({ ws, s, owner }: { ws: number; s: McpServer; owner: boolean }) {
  const update = useUpdateServer(ws);
  const refresh = useRefreshServer(ws);
  const del = useDeleteServer(ws);
  const [editing, setEditing] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const connect = useConnectAccount(ws);
  const me = useAuthStore((a) => a.user?.id);
  const reconnect = () => connect.mutate({ server_id: s.id }, { onSuccess: leave, onError: fail });
  const on = s.tools.filter((t) => t.policy !== "off").length;

  const doRefresh = () =>
    refresh.mutate(s.id, { onSuccess: (r) => toast(syncText(r.sync)), onError: fail });

  return (
    <section className="srv" aria-label={`Serveur ${s.name}`}>
      <div className="row flex-wrap" style={{ gap: 8 }}>
        <Ic icon={Plug} className="t2" />
        <h2 className="srvn mono">{s.name}</h2>
        <span className="cap">
          {[s.server_name && `${s.server_name}${s.server_version ? ` ${s.server_version}` : ""}`,
            `${plural(on, "outil actif", "outils actifs")} sur ${num(s.tools.length)}`,
            s.min_role === "viewer" ? "pour tous les membres" : "pour les éditeurs et les propriétaires",
          ].filter(Boolean).join(" · ")}
        </span>
        <span className="grow" />
        {owner && (
          <>
            <label className="switch" title={s.enabled ? "Actif\u00a0: ses outils peuvent être utilisés" : "Désactivé\u00a0: aucun de ses outils ne peut être utilisé"}>
              <input type="checkbox" role="switch" aria-label={`Utiliser le serveur ${s.name}`} checked={s.enabled}
                onChange={(e) => update.mutate({ id: s.id, enabled: e.target.checked }, { onError: fail })} />
              <span aria-hidden />
            </label>
            <MenuButton className="ib" label={`Actions pour ${s.name}`} align="right" width={240} items={[
              { label: "Vérifier les changements", icon: RefreshCw, onSelect: doRefresh },
              ...(s.account ? [{ label: "Se reconnecter", icon: LogIn, onSelect: reconnect }] : []),
              { label: "Modifier la connexion", icon: Pencil, onSelect: () => setEditing(true) },
              { label: "Retirer le serveur", icon: Trash2, onSelect: () => setDeleting(true) },
            ]}>
              <Ic icon={MoreHorizontal} />
            </MenuButton>
          </>
        )}
      </div>
      {owner && s.url && (
        <div className="cap mono" style={{ margin: "2px 0 0 26px", wordBreak: "break-all" }}>
          {s.url}{s.has_auth ? ` · clé ${s.auth_header || "Authorization"} enregistrée` : ""}
          {s.account && !s.account.expired ? ` · ${s.account.user_id === me ? "Connecté par votre compte" : "Connecté par le compte d'un autre propriétaire"}` : ""}
          {s.last_checked_at ? ` · vérifié ${dayText(s.last_checked_at)}` : ""}
        </div>
      )}
      {s.account?.expired && (
        <div className="notice err sm row flex-wrap" role="alert" style={{ marginTop: 10, gap: 8 }}>
          <span className="grow">La connexion au compte a expiré ou a été retirée.</span>
          <button className="btn" disabled={connect.isPending} onClick={reconnect}><Ic icon={LogIn} />Se reconnecter</button>
        </div>
      )}
      {s.last_error && !s.account?.expired && (
        <div className="notice err sm" role="alert" style={{ marginTop: 10 }}>
          <Ic icon={AlertTriangle} className="err-text" /> La dernière vérification a échoué&nbsp;: {s.last_error}
        </div>
      )}
      {s.tools.length === 0 ? (
        <div className="empty" style={{ marginTop: 12 }}>Ce serveur ne propose aucun outil.</div>
      ) : (
        <ul className="plist tools" aria-label={`Outils de ${s.name}`} style={{ marginTop: 12 }}>
          {s.tools.map((t) => <ToolRow key={t.id} ws={ws} server={s} t={t} owner={owner} />)}
        </ul>
      )}
      {editing && <ServerDialog ws={ws} server={s} onClose={() => setEditing(false)} />}
      {deleting && (
        <ConfirmDialog
          title="Retirer le serveur&nbsp;?"
          body={<>L'assistant ne verra plus les outils de <span className="mono">{s.name}</span>. La clé ou la connexion enregistrée est supprimée aussi.</>}
          action="Retirer"
          onClose={() => setDeleting(false)}
          onConfirm={() => del.mutate(s.id, { onSuccess: () => toast("Serveur retiré"), onError: fail })}
        />
      )}
    </section>
  );
}

function ToolRow({ ws, server, t, owner }: { ws: number; server: McpServer; t: McpTool; owner: boolean }) {
  const setPolicy = useSetPolicy(ws);
  const [review, setReview] = useState<ToolPolicy | null>(null);
  const [viewing, setViewing] = useState(false);
  const flagged = t.flags.length > 0;
  const blocked = t.status === "gone" || !t.nameable;

  const choose = (p: ToolPolicy) => {
    if (p === t.policy && t.status === "ok") return;
    if (p === "off") return setPolicy.mutate({ server: server.id, tool: t.id, policy: p }, { onError: fail });
    setReview(p); // activer un outil, ou en changer le réglage : le lire d'abord
  };

  return (
    <li className={`max-sm:flex-wrap ${t.policy === "off" || !t.usable ? "off" : ""}`}>
      <div className="pmain max-sm:basis-[calc(100%-40px)]!" style={{ cursor: "default" }}>
        <span className="row" style={{ gap: 6, flexWrap: "wrap" }}>
          <span className="tt mono">{t.name}</span>
          {t.title && <span className="t2 sm">{t.title}</span>}
          {t.hints.readOnlyHint && <span className="badge" title="Le serveur dit que cet outil ne fait que lire">Lecture seule</span>}
          {t.hints.destructiveHint && !t.hints.readOnlyHint && (
            <span className="badge warn" title="Le serveur dit que cet outil peut modifier ou supprimer des données">Peut modifier des données</span>
          )}
          {t.status === "changed" && (
            <span className="badge warn" title="Sa description ou ses données ont changé depuis son activation">
              <Ic icon={AlertTriangle} />Modifié&nbsp;: à relire avant usage
            </span>
          )}
          {t.status === "gone" && <span className="badge">N'est plus proposé</span>}
          {flagged && (
            <span className="badge err" title={t.flags.map(flagText).join("; ")}>
              <Ic icon={ShieldAlert} />Description suspecte
            </span>
          )}
        </span>
        <span className="t2 clamp2">{t.description || <span className="t3">Aucune description</span>}</span>
        {flagged && <span className="cap err-text">Repéré&nbsp;: {t.flags.map(flagText).join("\u00a0; ")}. Il ne peut être utilisé qu'avec votre accord.</span>}
        {!t.nameable && <span className="cap">Son nom ne peut pas être transmis à l'assistant.</span>}
      </div>
      <button className="ib" title="Ce que voit l'assistant" aria-label={`Détails de ${t.name}`} onClick={() => setViewing(true)}>
        <Ic icon={Eye} />
      </button>
      {owner ? (
        <div className="seg pol max-sm:ml-4!" role="radiogroup" aria-label={`Réglage de ${t.name}`}>
          {(["off", "ask", "auto"] as ToolPolicy[]).map((p) => {
            const disabled = setPolicy.isPending || (p !== "off" && blocked) || (p === "auto" && flagged);
            return (
              <button key={p} role="radio" aria-checked={t.policy === p} className={t.policy === p ? "on" : ""}
                disabled={disabled} title={p === "auto" && flagged ? "Impossible pour un outil à la description suspecte" : POLICY[p].help}
                onClick={() => choose(p)}>
                {POLICY[p].label}
              </button>
            );
          })}
        </div>
      ) : (
        <span className={`badge ${t.policy !== "off" && t.usable ? "ok" : ""}`} title={POLICY[t.policy].help}>
          {t.usable ? POLICY[t.policy].label : POLICY.off.label}
        </span>
      )}
      {(review || viewing) && (
        <ReviewDialog
          server={server}
          t={t}
          policy={review}
          onClose={() => (setReview(null), setViewing(false))}
          onConfirm={(p) => setPolicy.mutate({ server: server.id, tool: t.id, policy: p }, {
            onSuccess: () => toast(`${t.name}\u00a0: ${p === "ask" ? "demande avant chaque appel" : "appelé sans demander"}`),
            onError: fail,
          })}
        />
      )}
    </li>
  );
}

/** Ce que l'assistant recevra sur un outil ; l'activer, c'est approuver ce texte. */
function ReviewDialog({ server, t, policy, onClose, onConfirm }: {
  server: McpServer; t: McpTool; policy: ToolPolicy | null; onClose: () => void; onConfirm: (p: ToolPolicy) => void;
}) {
  const props = (t.input_schema?.properties ?? {}) as Record<string, { type?: string; description?: string }>;
  const required = new Set((t.input_schema?.required as string[] | undefined) ?? []);
  return (
    <Dialog title={policy ? `Activer ${t.name}\u00a0?` : t.name} onClose={onClose}>
      {policy && (
        <p className="t2" style={{ marginBottom: 12 }}>
          L'assistant recevra cette description et la liste de ces données. Si le serveur les change plus tard, l'outil
          est désactivé jusqu'à votre nouvelle lecture.
        </p>
      )}
      <div className="flab">Description</div>
      <div className="rvbox">{t.description || <span className="t3">Aucune description</span>}</div>
      <div className="flab" style={{ marginTop: 12 }}>Données demandées</div>
      {Object.keys(props).length === 0 ? (
        <div className="cap">Aucune</div>
      ) : (
        <ul className="rvin">
          {Object.entries(props).map(([k, v]) => (
            <li key={k}>
              <span className="mono">{k}</span>
              <span className="cap"> {v?.type ?? "libre"}{required.has(k) ? ", obligatoire" : ""}</span>
              {v?.description && <div className="t2 sm">{v.description}</div>}
            </li>
          ))}
        </ul>
      )}
      {t.flags.length > 0 && (
        <div className="notice err sm" style={{ marginTop: 12 }}>
          <Ic icon={ShieldAlert} className="err-text" /> Attention&nbsp;: {t.flags.map(flagText).join("\u00a0; ")}.
          Un outil de ce genre peut chercher à influencer l'assistant. Votre accord sera demandé avant chaque appel.
        </div>
      )}
      <div className="cap" style={{ marginTop: 12 }}>
        Serveur <span className="mono">{server.name}</span>{t.model_name && <> · nom pour l'assistant&nbsp;: <span className="mono">{t.model_name}</span></>}
      </div>
      <div className="row flex-wrap" style={{ marginTop: 24 }}>
        <span className="grow" />
        <button className="btn ghost" onClick={onClose}>{policy ? "Annuler" : "Fermer"}</button>
        {policy && (
          <button className="btn pri" onClick={() => (onConfirm(policy), onClose())}>
            {policy === "ask" ? "Activer et demander" : "Activer sans demander"}
          </button>
        )}
      </div>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// Ajouter ou modifier un serveur
// ---------------------------------------------------------------------------

/** Case réservée à l'administrateur : un serveur sur cet ordinateur ou sur le réseau local. */
export function LocalAddress({ checked, onChange }: { checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <label className="row cap" style={{ gap: 6, marginTop: 6 }}>
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      Autoriser cette adresse locale
    </label>
  );
}

function ServerDialog({ ws, server, start, onClose }: { ws: number; server?: McpServer; start?: Partial<Suggested>; onClose: () => void }) {
  const add = useAddServer(ws);
  const update = useUpdateServer(ws);
  const [name, setName] = useState(server?.name ?? start?.name ?? "");
  const [url, setUrl] = useState(server?.url ?? start?.url ?? "");
  const [header, setHeader] = useState(server?.auth_header ?? "Authorization");
  const [value, setValue] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [minRole, setMinRole] = useState<"viewer" | "editor">(server?.min_role ?? "editor");
  const admin = useAuthStore((s) => !!s.user?.is_admin);
  const [local, setLocal] = useState(!!server?.allow_local);
  const [error, setError] = useState<string | null>(null);
  const connect = useConnectAccount(ws);
  // Ce que le serveur demande après un premier essai : une connexion, et parfois un identifiant créé chez le service.
  const [needs, setNeeds] = useState<"login" | "client" | null>(null);
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const busy = add.isPending || update.isPending || connect.isPending;
  const refused = (e: unknown) => {
    const code = e instanceof ApiError ? (e.data as { code?: string } | undefined)?.code : undefined;
    if (code === "login_required") setNeeds("login");
    if (code === "client_needed") setNeeds("client");
    setError((e as Error).message);
  };

  const nameOk = SERVER_NAME_RE.test(name.trim());
  let urlOk = false;
  try {
    urlOk = ["https:", "http:"].includes(new URL(url.trim()).protocol);
  } catch {
    urlOk = false;
  }
  const moved = !!server && url.trim() !== server.url;

  // Une clé déjà tapée ne doit pas partir vers le serveur proposé.
  const pick = (s: Suggested) => (setName(s.name), setUrl(s.url), setValue(""), setLocal(false), setNeeds(null), setClientId(""), setError(null));

  const submit = () => {
    if (!nameOk || !urlOk || busy) return;
    setError(null);
    const body: ServerIn = { name: name.trim(), url: url.trim(), min_role: minRole };
    if (local) body.allow_local = true;
    if (value) {
      body.auth_value = value;
      body.auth_header = header.trim() || "Authorization";
    }
    if (needs && !value) {
      const own = clientId.trim() ? { client_id: clientId.trim(), client_secret: clientSecret.trim() || undefined } : {};
      connect.mutate({ ...body, ...own }, { onSuccess: leave, onError: refused });
      return;
    }
    if (!server) {
      add.mutate(body, {
        onSuccess: (s) => {
          toast(`Connecté à ${s.name}\u00a0: ${plural(s.tools.length, "outil trouvé", "outils trouvés")}, à activer un par un.`);
          onClose();
        },
        onError: refused,
      });
      return;
    }
    const patch: Parameters<typeof update.mutate>[0] = { id: server.id };
    if (body.name !== server.name) patch.name = body.name;
    if (moved) {
      patch.url = body.url;
      if (admin) patch.allow_local = local;
    }
    if (minRole !== server.min_role) patch.min_role = minRole;
    if (value) Object.assign(patch, { auth_value: value, auth_header: body.auth_header });
    else if (clearKey) patch.auth_value = "";
    else if (server.has_auth && header.trim() && header.trim() !== server.auth_header) patch.auth_header = header.trim();
    update.mutate(patch, {
      onSuccess: () => (toast("Connexion enregistrée"), onClose()),
      onError: (e) => setError((e as Error).message),
    });
  };

  return (
    <Dialog title={server ? `Modifier ${server.name}` : "Ajouter un serveur MCP"} onClose={onClose}>
      <form onSubmit={(e) => (e.preventDefault(), submit())}>
        <label className="flab" htmlFor="mcp-name">Nom</label>
        <input id="mcp-name" className="input mono" value={name} maxLength={24} placeholder="agenda"
          onChange={(e) => setName(e.target.value.toLowerCase())} aria-invalid={!!name && !nameOk} />
        <div className="cap" style={{ marginTop: 4 }}>
          {name && !nameOk
            ? "2 à 24 lettres minuscules, chiffres ou _, en commençant par une lettre"
            : "Court\u00a0: il apparaît dans le nom des outils (agenda__recherche)."}
        </div>

        <label className="flab" htmlFor="mcp-url" style={{ marginTop: 16 }}>Adresse</label>
        <input id="mcp-url" className="input mono" style={{ maxWidth: "none" }} value={url} type="url"
          placeholder="https://agenda.exemple.fr/mcp" onChange={(e) => (setUrl(e.target.value), setNeeds(null), setError(null))} />
        <div className="cap" style={{ marginTop: 4 }}>
          {moved ? `Une nouvelle adresse désactive tous les outils jusqu'à votre nouvelle lecture.${server?.has_auth ? " Si elle change de site, saisissez de nouveau la clé." : server?.account ? " Si elle change de site, la connexion au compte est supprimée." : ""}`
            : "Adresse https d'un serveur MCP. Les adresses de votre réseau local sont refusées."}
        </div>
        {admin && (!server || moved) && <LocalAddress checked={local} onChange={setLocal} />}

        <div className="row flex-wrap" style={{ gap: 12, marginTop: 16, alignItems: "flex-start" }}>
          <div style={{ flex: "0 0 160px" }}>
            <label className="flab" htmlFor="mcp-h">En-tête de la clé</label>
            <input id="mcp-h" className="input mono" value={header} onChange={(e) => setHeader(e.target.value)} />
          </div>
          <div className="grow">
            <label className="flab" htmlFor="mcp-v">Clé</label>
            <input id="mcp-v" className="input" style={{ maxWidth: "none" }} type="password" autoComplete="off" value={value}
              placeholder={server?.has_auth ? "Enregistrée · tapez pour la remplacer" : "Bearer … (facultatif)"}
              onChange={(e) => (setValue(e.target.value), setClearKey(false))} />
          </div>
        </div>
        <div className="cap" style={{ marginTop: 4 }}>Gardée sur le serveur et jamais réaffichée.</div>
        {server?.has_auth && (
          <label className="row cap" style={{ gap: 6, marginTop: 6 }}>
            <input type="checkbox" checked={clearKey} disabled={!!value} onChange={(e) => setClearKey(e.target.checked)} />
            Supprimer la clé enregistrée
          </label>
        )}

        <fieldset className="scope" style={{ marginTop: 16 }}>
          <legend className="flab">Qui peut utiliser ses outils</legend>
          <label className="row" style={{ gap: 8 }}>
            <input type="radio" name="minrole" checked={minRole === "editor"} onChange={() => setMinRole("editor")} />
            Les éditeurs et les propriétaires
          </label>
          <label className="row" style={{ gap: 8 }}>
            <input type="radio" name="minrole" checked={minRole === "viewer"} onChange={() => setMinRole("viewer")} />
            Tous les membres de l'espace
          </label>
        </fieldset>

        {needs === "client" && (
          <div style={{ marginTop: 16 }}>
            <label className="flab" htmlFor="mcp-cid">Identifiant donné par le service</label>
            <input id="mcp-cid" className="input mono" style={{ maxWidth: "none" }} autoComplete="off" value={clientId} onChange={(e) => setClientId(e.target.value)} />
            <label className="flab" htmlFor="mcp-cs" style={{ marginTop: 12 }}>Code secret donné par le service (facultatif)</label>
            <input id="mcp-cs" className="input" style={{ maxWidth: "none" }} type="password" autoComplete="off" value={clientSecret} onChange={(e) => setClientSecret(e.target.value)} />
          </div>
        )}
        {error && <div className={`notice sm ${needs === "login" ? "" : "err"}`} role="alert" style={{ marginTop: 16 }}>{error}</div>}
        {needs && !value && (
          <div className="cap" style={{ marginTop: 8 }}>
            Vous allez ouvrir la page de connexion du service, puis revenir ici. Les outils que vous activerez agiront avec
            votre compte, aussi pour les autres personnes choisies ci-dessus.
          </div>
        )}
        <div className="row flex-wrap" style={{ marginTop: 24 }}>
          <span className="grow" />
          <button type="button" className="btn ghost" onClick={onClose}>Annuler</button>
          <button type="submit" className="btn pri" disabled={!nameOk || !urlOk || busy || (needs === "client" && !value && !clientId.trim())}>
            {busy ? "Connexion…" : needs && !value ? "Se connecter" : server ? "Enregistrer" : "Connecter"}
          </button>
        </div>
        {!server && <SuggestedServers picked={url.trim()} onPick={pick} />}
      </form>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// Derniers appels (propriétaires)
// ---------------------------------------------------------------------------

function CallLog({ ws }: { ws: number }) {
  const [open, setOpen] = useState(false);
  const calls = useMcpCalls(ws, open);
  return (
    <>
      <h2 className="ph2">
        <button className="lnk" aria-expanded={open} onClick={() => setOpen(!open)}>Derniers appels</button>
      </h2>
      {open && calls.isLoading && <div className="sk" style={{ height: 64 }} />}
      {open && calls.isError && <div className="notice err">La liste des appels n'a pas pu être chargée.</div>}
      {open && calls.isSuccess && (calls.data.length === 0 ? (
        <div className="empty">Aucun appel.</div>
      ) : (
        <div className="overflow-x-auto">
          <table className="calls">
            <thead><tr><th>Quand</th><th>Outil</th><th>Résultat</th><th>Pourquoi demander</th><th>Durée</th></tr></thead>
            <tbody>{calls.data.map((c: McpCall) => (
              <tr key={c.id}>
                <td>{c.created_at ? when(c.created_at) : ""}</td>
                <td className="mono">{c.server}__{c.tool}</td>
                <td className={c.status === "failed" || c.status === "blocked" ? "err-text" : ""} title={c.error ?? undefined}>
                  {STATUS_TEXT[c.status] ?? c.status}
                </td>
                <td>{c.ask_reason ? REASON_TEXT[c.ask_reason] ?? c.ask_reason : ""}</td>
                <td>{c.ms != null ? `${num(c.ms)} ms` : ""}</td>
              </tr>
            ))}</tbody>
          </table>
        </div>
      ))}
    </>
  );
}
