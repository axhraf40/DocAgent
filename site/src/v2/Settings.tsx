/**
 * Paramètres : /w/:ws/settings?s=<section>. D'abord ce qui concerne la personne
 * (compte, apparence, notifications, utilisation), puis l'espace ouvert. Les
 * préférences sont sur le serveur ; le thème reste sur l'appareil.
 */
import { useEffect, useState, type ReactNode } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Bell, ChevronDown, Copy, Gauge, KeyRound, Loader2, Palette, Trash2, User as UserIcon, Users } from "lucide-react";
import { toast } from "sonner";
import { ApiError, api } from "@/lib/api";
import { useAuthStore } from "@/stores/authStore";
import { useThemeStore } from "@/stores/useThemeStore";
import type { KnowledgeBase, WorkspaceMember, WorkspaceRole } from "@/types";
import { qk, useWorkspaceList } from "./data";
import { ago } from "./notify";
import { MODE_LABEL, kindOn, usePrefs, useSavePreferences, useSignedIn, type UiPrefs } from "./prefs";
import { dayLevel, fmtDate, fmtTokens, num, resetTime, shortModel, type DayCalls } from "./usage";
import { ConfirmDialog, Ic } from "./ui";
import type { Mode } from "./types";

export const SECTIONS = [
  { id: "account", label: "Compte", icon: UserIcon },
  { id: "appearance", label: "Apparence et comportement", icon: Palette },
  { id: "notifications", label: "Notifications", icon: Bell },
  { id: "usage", label: "Utilisation et limite", icon: Gauge },
  { id: "workspace", label: "Espace", icon: Users },
] as const;
export type Section = (typeof SECTIONS)[number]["id"];

export const sectionOf = (s: string | null): Section => (SECTIONS.some((x) => x.id === s) ? (s as Section) : "account");

function Switch({ on, onChange, label, disabled }: { on: boolean; onChange: (v: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      className={`sw ${on ? "on" : ""}`}
      onClick={() => onChange(!on)}
    />
  );
}

function Field({ label, help, children }: { label: string; help?: ReactNode; children: ReactNode }) {
  return (
    <div className="fld">
      <div>
        <div className="lb">{label}</div>
        {help && <div className="hp">{help}</div>}
      </div>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

const errText = (e: unknown, fallback: string) => (e as Error)?.message || fallback;

// ---------------------------------------------------------------------------
// Compte
// ---------------------------------------------------------------------------

interface TokenOut {
  id: number;
  name: string;
  prefix: string;
  created_at: string;
  expires_at: string | null;
  last_used_at: string | null;
  revoked: boolean;
}

const toLogin = () => window.location.assign("/login");

/** Ferme la session sur le serveur : le cookie n'est pas lisible d'ici. */
async function signOut(everywhere: boolean) {
  try {
    await api.post(`/auth/logout${everywhere ? "?everywhere=true" : ""}`);
    toLogin();
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) toLogin(); // déjà déconnecté
    else toast.error(errText(e, "La déconnexion a échoué"));
  }
}

function About() {
  return (
    <Field label="À propos">
      <span className="sm t2">
        Interface adaptée de{" "}
        <a className="underline underline-offset-2" href="https://github.com/LeDat98/NexusRAG" target="_blank" rel="noreferrer">NexusRAG</a>, © 2026 Le Duc Dat, licence MIT
      </span>
    </Field>
  );
}

function AccountSection() {
  const user = useAuthStore((s) => s.user);
  const signedIn = useSignedIn();
  const qc = useQueryClient();
  const [name, setName] = useState(user?.name ?? "");
  useEffect(() => setName(user?.name ?? ""), [user?.name]);
  const [pw, setPw] = useState({ current: "", next: "", again: "" });
  const [tokName, setTokName] = useState("");
  const [tokDays, setTokDays] = useState("90");
  const [fresh, setFresh] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<null | "everywhere" | { revoke: TokenOut }>(null);
  const tokens = useQuery({ queryKey: ["me", "tokens"], queryFn: () => api.get<TokenOut[]>("/auth/tokens"), enabled: signedIn });

  if (!signedIn) {
    return (
      <>
        <div className="notice">Connectez-vous pour gérer votre compte. <a className="underline underline-offset-2" href="/login">Se connecter</a></div>
        <About />
      </>
    );
  }

  const saveName = async () => {
    try {
      const r = await api.patch<{ name: string }>("/me/profile", { name: name.trim() });
      useAuthStore.setState({ user: { ...user!, name: r.name } });
      toast.success("Nom enregistré");
    } catch (e) {
      toast.error(errText(e, "Le nom n'a pas pu être enregistré"));
    }
  };
  const pwProblem = !pw.next ? null : pw.next.length < 8 ? "Au moins 8 caractères." : pw.again && pw.again !== pw.next ? "Les deux nouveaux mots de passe sont différents." : null;
  const changePw = async () => {
    try {
      await api.post("/auth/password", { current_password: pw.current, new_password: pw.next });
      toLogin();
    } catch (e) {
      toast.error(errText(e, "Le mot de passe n'a pas pu être changé"));
    }
  };
  const createToken = async () => {
    try {
      const days = Number(tokDays);
      const t = await api.post<TokenOut & { token: string }>("/auth/tokens", { name: tokName.trim(), expires_days: days > 0 ? days : null });
      setFresh(t.token);
      setTokName("");
      await qc.invalidateQueries({ queryKey: ["me", "tokens"] });
    } catch (e) {
      toast.error(errText(e, "Le jeton n'a pas pu être créé"));
    }
  };
  const live = (tokens.data ?? []).filter((t) => !t.revoked);

  return (
    <>
      <Field label="Nom" help={<span className="break-all">{user?.email}</span>}>
        <div className="row" style={{ gap: 8 }}>
          <input className="input" aria-label="Nom" value={name} maxLength={200} onChange={(e) => setName(e.target.value)} />
          <button className="btn sec" disabled={!name.trim() || name.trim() === (user?.name ?? "")} onClick={saveName}>Enregistrer</button>
        </div>
      </Field>
      {user?.auth_provider === "google" ? (
        <Field label="Mot de passe">
          <span className="sm t2">Vous vous connectez avec Google&nbsp;: votre mot de passe se gère dans votre compte Google.</span>
        </Field>
      ) : (
        <Field label="Mot de passe" help="Le changer vous déconnecte partout, y compris ici.">
          <div style={{ display: "grid", gap: 8, maxWidth: 440 }}>
            <input className="input" type="password" aria-label="Mot de passe actuel" placeholder="Mot de passe actuel" autoComplete="current-password" value={pw.current} onChange={(e) => setPw({ ...pw, current: e.target.value })} />
            <input className="input" type="password" aria-label="Nouveau mot de passe" placeholder="Nouveau mot de passe" autoComplete="new-password" value={pw.next} onChange={(e) => setPw({ ...pw, next: e.target.value })} />
            <input className="input" type="password" aria-label="Nouveau mot de passe, encore" placeholder="Nouveau mot de passe, encore" autoComplete="new-password" value={pw.again} onChange={(e) => setPw({ ...pw, again: e.target.value })} />
            {pwProblem && <span className="sm warn-text">{pwProblem}</span>}
            <div><button className="btn sec" disabled={!pw.current || !pw.next || pw.next !== pw.again || !!pwProblem} onClick={changePw}>Changer le mot de passe</button></div>
          </div>
        </Field>
      )}
      <Field label="Jetons d'accès" help="Pour utiliser DocAgent depuis un script. Un jeton n'est affiché qu'une fois, à sa création.">
        <div style={{ display: "grid", gap: 8 }}>
          {fresh && (
            <div className="notice sm" role="status">
              <div style={{ marginBottom: 6 }}>Copiez-le maintenant&nbsp;: il ne sera plus affiché.</div>
              <div className="row" style={{ gap: 8 }}>
                <code className="mono" style={{ wordBreak: "break-all", flex: 1 }}>{fresh}</code>
                <button className="ib cp" title="Copier" aria-label="Copier le jeton" onClick={() => navigator.clipboard?.writeText(fresh).then(() => toast.success("Copié"))}><Ic icon={Copy} /></button>
              </div>
            </div>
          )}
          {tokens.isLoading ? <Ic icon={Loader2} className="spin" /> : tokens.isError ? (
            <span className="sm err-text">Vos jetons n'ont pas pu être chargés.</span>
          ) : live.length === 0 ? (
            <span className="sm t2">Aucun jeton.</span>
          ) : (
            <ul className="tlist" aria-label="Vos jetons">
              {live.map((t) => (
                <li key={t.id} className="row" style={{ gap: 8, padding: "4px 0" }}>
                  <Ic icon={KeyRound} className="t3" />
                  <span style={{ flex: 1, minWidth: 0 }}>
                    <span style={{ fontWeight: 500 }}>{t.name}</span> <span className="mono t3">{t.prefix}…</span>
                    <span className="cap" style={{ display: "block" }}>
                      {t.last_used_at ? `Utilisé le ${fmtDate(t.last_used_at)}` : "Jamais utilisé"}
                      {t.expires_at ? ` · expire le ${fmtDate(t.expires_at)}` : " · sans expiration"}
                    </span>
                  </span>
                  <button className="ib cp" title="Révoquer" aria-label={`Révoquer ${t.name}`} onClick={() => setConfirm({ revoke: t })}><Ic icon={Trash2} /></button>
                </li>
              ))}
            </ul>
          )}
          <div className="row flex-wrap" style={{ gap: 8, maxWidth: 480 }}>
            <input className="input min-w-40 flex-1" aria-label="Nom du jeton" placeholder="Ex.&nbsp;: script du portable" value={tokName} maxLength={100} onChange={(e) => setTokName(e.target.value)} />
            <span className="sel" style={{ width: 150 }}>
              <select aria-label="Durée du jeton" value={tokDays} onChange={(e) => setTokDays(e.target.value)}>
                <option value="30">30 jours</option>
                <option value="90">90 jours</option>
                <option value="365">1 an</option>
                <option value="0">Sans expiration</option>
              </select>
              <Ic icon={ChevronDown} />
            </span>
            <button className="btn sec" disabled={!tokName.trim()} onClick={createToken}>Créer</button>
          </div>
        </div>
      </Field>
      <Field label="Sessions" help="«&nbsp;Partout&nbsp;» ferme aussi vos autres navigateurs. Les jetons d'accès continuent de marcher.">
        <div className="row flex-wrap" style={{ gap: 8 }}>
          <button className="btn sec" onClick={() => void signOut(false)}>Se déconnecter</button>
          <button className="btn sec dangerous" onClick={() => setConfirm("everywhere")}>Se déconnecter partout</button>
        </div>
      </Field>
      <About />
      {confirm === "everywhere" && (
        <ConfirmDialog
          title="Se déconnecter partout&nbsp;?"
          body="Toutes vos sessions seront fermées, y compris celle-ci. Vous devrez vous reconnecter."
          action="Se déconnecter partout"
          onClose={() => setConfirm(null)}
          onConfirm={() => void signOut(true)}
        />
      )}
      {confirm && typeof confirm === "object" && (
        <ConfirmDialog
          title={`Révoquer «\u00a0${confirm.revoke.name}\u00a0»\u00a0?`}
          body="Les scripts qui l'utilisent cesseront aussitôt de marcher."
          action="Révoquer"
          onClose={() => setConfirm(null)}
          onConfirm={async () => {
            try {
              await api.delete(`/auth/tokens/${confirm.revoke.id}`);
              await qc.invalidateQueries({ queryKey: ["me", "tokens"] });
            } catch (e) {
              toast.error(errText(e, "Le jeton n'a pas pu être révoqué"));
            }
          }}
        />
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
// Apparence et comportement
// ---------------------------------------------------------------------------

const TOGGLES: { key: keyof Omit<UiPrefs, "default_mode">; label: string; help: string }[] = [
  { key: "reasoning", label: "Montrer les étapes pendant la réponse", help: "Les étapes de l'assistant restent ouvertes pendant qu'il prépare la réponse, puis se replient en une ligne." },
  { key: "followups", label: "Questions proposées", help: "Des questions auxquelles vos documents peuvent répondre\u00a0: au début d'une conversation et sous une réponse." },
  { key: "tab_complete", label: "Compléter la question avec Tab", help: "Une suggestion apparaît en gris dans la zone de question\u00a0; la touche Tab l'accepte." },
  { key: "usage_line", label: "Détails sous chaque réponse", help: "Le modèle utilisé et le temps de réponse." },
  { key: "skill_offers", label: "Proposer de créer une compétence", help: "Quand vous demandez souvent le même genre de travail, propose de l'enregistrer comme compétence." },
  { key: "toasts", label: "Message à chaque notification", help: "Un court message s'affiche dans un coin de l'écran. La cloche les compte dans tous les cas." },
];

const MODE_HELP: Record<Mode, string> = {
  Quick: "Réponse rapide, à partir des passages les plus utiles",
  Thorough: "Lit davantage et compare les documents",
  Research: "Prépare plusieurs questions et rédige un rapport avec ses sources",
};

function AppearanceSection() {
  const { theme, setTheme } = useThemeStore();
  const ui = usePrefs((s) => s.ui);
  const save = useSavePreferences();
  const set = (patch: Partial<UiPrefs>) => save({ ui: patch }).catch((e) => toast.error(errText(e, "Le réglage n'a pas pu être enregistré")));
  return (
    <>
      <Field label="Thème" help="Gardé sur cet appareil.">
        <div className="seg pol" role="radiogroup" aria-label="Thème" style={{ margin: 0 }}>
          {(["light", "dark"] as const).map((t) => (
            <button key={t} role="radio" aria-checked={theme === t} className={theme === t ? "on" : ""} onClick={() => setTheme(t)}>
              {t === "light" ? "Clair" : "Sombre"}
            </button>
          ))}
        </div>
      </Field>
      {TOGGLES.map((t) => (
        <Field key={t.key} label={t.label} help={t.help}>
          <Switch on={ui[t.key]} label={t.label} onChange={(v) => set({ [t.key]: v })} />
        </Field>
      ))}
      <Field label="Mode de réponse d'une nouvelle conversation" help="Vous pouvez toujours le changer à chaque question.">
        <div role="radiogroup" aria-label="Mode de réponse d'une nouvelle conversation" style={{ maxWidth: 440 }}>
          {(["Quick", "Thorough", "Research"] as const).map((m) => (
            <div
              key={m}
              role="radio"
              tabIndex={0}
              aria-checked={ui.default_mode === m}
              className={`radio ${ui.default_mode === m ? "on" : ""}`}
              onClick={() => set({ default_mode: m })}
              onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), set({ default_mode: m }))}
            >
              <i aria-hidden="true" />
              <span>
                <span style={{ display: "block", fontWeight: 500 }}>{MODE_LABEL[m]}</span>
                <span className="sm t2">{MODE_HELP[m]}</span>
              </span>
            </div>
          ))}
        </div>
      </Field>
    </>
  );
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

function NotificationsSection() {
  const { notify, kinds, loaded } = usePrefs();
  const save = useSavePreferences();
  if (!loaded) return <p className="sm t2">Vos préférences ne sont pas encore chargées.</p>;
  return (
    <>
      <p className="sm t2" style={{ margin: "0 0 8px" }}>Choisissez ce qui arrive dans votre cloche.</p>
      {kinds.map((k) => (
        <Field key={k.kind} label={k.label} help={<>{k.description}<span style={{ display: "block", marginTop: 4 }} className="t3">Qui la reçoit&nbsp;: {k.who}</span></>}>
          <Switch
            on={kindOn(notify, k.kind)}
            label={k.label}
            onChange={(v) => save({ notify: { [k.kind]: v } }).catch((e) => toast.error(errText(e, "Le réglage n'a pas pu être enregistré")))}
          />
        </Field>
      ))}
    </>
  );
}

// ---------------------------------------------------------------------------
// Utilisation et limite
// ---------------------------------------------------------------------------

interface MyUsage extends DayCalls {
  since: string;
  /** appels au modèle ce mois-ci */
  requests: number;
  /** affichés seulement si le serveur les compte */
  questions?: number | null;
  answers?: number | null;
  by_model: { model: string; requests: number; input_tokens?: number; output_tokens?: number }[];
  by_kind: Record<string, { requests: number }>;
}

export const KIND_LABEL: Record<string, string> = {
  chat: "Réponses",
  query: "Recherches",
  ingest: "Lecture des documents",
  suggestions: "Questions proposées",
  prompt_library: "Questions fréquentes",
  tool_choice: "Choix d'un outil connecté",
  skill_draft: "Brouillons de compétences",
  skill_suggest: "Propositions de compétences",
  research: "Recherches approfondies",
  compare: "Comparaisons",
};

const BAR = { ok: "var(--accent)", warn: "var(--warning)", exceeded: "var(--danger)" };

function Kpi({ label, value, id }: { label: string; value: string; id?: string }) {
  return <div><div className="cap">{label}</div><div className="ph2" data-testid={id} style={{ margin: 0 }}>{value}</div></div>;
}

function UsageSection() {
  const q = useQuery({ queryKey: ["me", "usage"], queryFn: () => api.get<MyUsage>("/me/usage") });
  if (q.isLoading) return <Ic icon={Loader2} className="spin" />;
  if (q.isError || !q.data) return <div className="notice err">Votre utilisation n'a pas pu être chargée.</div>;
  const u = q.data;
  const level = dayLevel(u);
  const today = u.calls_today ?? 0;
  const limit = u.calls_limit ?? 0;
  const share = limit ? Math.min(100, Math.round((today / limit) * 100)) : 0;
  const kinds = Object.entries(u.by_kind ?? {}).sort((x, y) => y[1].requests - x[1].requests);
  const models = u.by_model ?? [];
  const tokens = models.some((m) => m.input_tokens || m.output_tokens);
  return (
    <>
      <p className="sm t2" style={{ margin: "0 0 16px" }}>
        Les modèles sont gratuits, mais le nombre d'appels par jour est limité. Une question demande plusieurs appels.
      </p>
      <div className="flex flex-wrap" style={{ gap: "16px 32px", marginBottom: 8 }}>
        {level && <Kpi label="Appels aujourd'hui" value={`${num(today)} sur ${num(limit)}`} id="today" />}
        <Kpi label={`Appels depuis le ${fmtDate(u.since)}`} value={num(u.requests)} id="month" />
        {u.questions != null && <Kpi label="Questions posées" value={num(u.questions)} />}
        {u.answers != null && <Kpi label="Réponses reçues" value={num(u.answers)} />}
      </div>
      {level && (
        <Field label="Limite gratuite du jour" help={`Le compteur repart à zéro chaque jour à ${resetTime()}.`}>
          <div style={{ maxWidth: 440 }}>
            <div className="row" style={{ justifyContent: "space-between", fontSize: 13 }}>
              <span>
                {level === "exceeded" ? "Limite atteinte\u00a0: les réponses peuvent échouer jusqu'à la remise à zéro." : level === "warn" ? "La limite est presque atteinte." : `Encore ${num(limit - today)} appels aujourd'hui.`}
              </span>
              <span className={level === "exceeded" ? "err-text" : level === "warn" ? "warn-text" : "t2"}>{share}&nbsp;%</span>
            </div>
            <div className="prog" role="progressbar" aria-label="Limite du jour utilisée" aria-valuemin={0} aria-valuemax={100} aria-valuenow={share} style={{ height: 6 }}>
              <i style={{ width: `${share}%`, background: BAR[level] }} />
            </div>
          </div>
        </Field>
      )}
      <h3 className="ph3">Par modèle</h3>
      {models.length === 0 ? <p className="sm t2">Rien ce mois-ci.</p> : (
        <div className="overflow-x-auto">
          <table className="dt" aria-label="Utilisation par modèle">
            <thead><tr><th>Modèle</th><th className="num">Appels</th>{tokens && <th className="num">Jetons lus / écrits</th>}</tr></thead>
            <tbody>
              {models.map((m) => (
                <tr key={m.model}>
                  <td className="break-words">{!m.model || m.model === "unknown" ? <span className="t2">Non précisé</span> : shortModel(m.model)}</td>
                  <td className="num">{num(m.requests)}</td>
                  {tokens && <td className="num">{fmtTokens(m.input_tokens ?? 0)} / {fmtTokens(m.output_tokens ?? 0)}</td>}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {kinds.length > 0 && (
        <>
          <h3 className="ph3">Par type de travail</h3>
          <table className="dt" aria-label="Utilisation par type de travail">
            <thead><tr><th>Travail</th><th className="num">Appels</th></tr></thead>
            <tbody>
              {kinds.map(([k, v]) => <tr key={k}><td>{KIND_LABEL[k] ?? k}</td><td className="num">{num(v.requests)}</td></tr>)}
            </tbody>
          </table>
        </>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
// Espace
// ---------------------------------------------------------------------------

/** L'espace commun à tous les comptes, créé par le serveur. */
const HOME = 1;

export const ROLE_LABEL: Record<WorkspaceRole, string> = { viewer: "Lecteur", editor: "Éditeur", owner: "Propriétaire" };
const roleOptions = (Object.keys(ROLE_LABEL) as WorkspaceRole[]).map((r) => <option key={r} value={r}>{ROLE_LABEL[r]}</option>);

function MembersField({ ws }: { ws: number }) {
  const qc = useQueryClient();
  const me = useAuthStore((s) => s.user);
  const key = ["v2", "members", ws];
  const q = useQuery({ queryKey: key, queryFn: () => api.get<WorkspaceMember[]>(`/workspaces/${ws}/members`) });
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<WorkspaceRole>("viewer");
  const [remove, setRemove] = useState<WorkspaceMember | null>(null);
  const run = async (p: Promise<unknown>, fail: string) => {
    try {
      await p;
      await qc.invalidateQueries({ queryKey: key });
      return true;
    } catch (e) {
      toast.error(errText(e, fail));
      return false;
    }
  };
  return (
    <Field label="Membres" help="Les lecteurs posent des questions&nbsp;; les éditeurs ajoutent aussi des documents&nbsp;; les propriétaires gèrent les paramètres et les membres.">
      <div style={{ display: "grid", gap: 8 }}>
        {q.isLoading ? <Ic icon={Loader2} className="spin" /> : q.isError ? (
          <span className="sm err-text">Les membres n'ont pas pu être chargés.</span>
        ) : (
          <ul className="tlist" aria-label="Membres">
            {(q.data ?? []).map((m) => (
              <li key={m.user_id} className="row flex-wrap" style={{ gap: 8, padding: "4px 0" }}>
                <span className="min-w-32 flex-1 break-words">
                  <span style={{ fontWeight: 500 }}>{m.name || m.email}</span>{m.user_id === me?.id && <span className="t3"> (vous)</span>}
                  {m.name && <span className="cap" style={{ display: "block" }}>{m.email}</span>}
                </span>
                <span className="sel" style={{ width: 136 }}>
                  <select aria-label={`Rôle de ${m.email}`} value={m.role} onChange={(e) => run(api.patch(`/workspaces/${ws}/members/${m.user_id}`, { role: e.target.value }), "Le rôle n'a pas pu être changé")}>
                    {roleOptions}
                  </select>
                  <Ic icon={ChevronDown} />
                </span>
                <button className="ib cp" title="Retirer" aria-label={`Retirer ${m.email}`} onClick={() => setRemove(m)}><Ic icon={Trash2} /></button>
              </li>
            ))}
          </ul>
        )}
        <div className="row flex-wrap" style={{ gap: 8, maxWidth: 480 }}>
          <input className="input min-w-40 flex-1" type="email" aria-label="Adresse e-mail à ajouter" placeholder="nom@exemple.fr" value={email} onChange={(e) => setEmail(e.target.value)} />
          <span className="sel" style={{ width: 136 }}>
            <select aria-label="Rôle du nouveau membre" value={role} onChange={(e) => setRole(e.target.value as WorkspaceRole)}>{roleOptions}</select>
            <Ic icon={ChevronDown} />
          </span>
          <button
            className="btn sec"
            disabled={!/^\S+@\S+$/.test(email.trim())}
            onClick={async () => (await run(api.post(`/workspaces/${ws}/members`, { email: email.trim(), role }), "Le membre n'a pas pu être ajouté")) && setEmail("")}
          >
            Ajouter
          </button>
        </div>
      </div>
      {remove && (
        <ConfirmDialog
          title={`Retirer ${remove.email}\u00a0?`}
          body="Cette personne perd aussitôt l'accès à l'espace et à ses notifications."
          action="Retirer"
          onClose={() => setRemove(null)}
          onConfirm={() => void run(api.delete(`/workspaces/${ws}/members/${remove.user_id}`), "Le membre n'a pas pu être retiré")}
        />
      )}
    </Field>
  );
}

interface Models {
  ready: boolean;
  models: { id: string; label: string; failed_seconds: number | null }[];
}

function ModelField({ value, onChange }: { value: string; onChange: (id: string) => void }) {
  const q = useQuery({ queryKey: ["v2", "models", "settings"], queryFn: () => api.get<Models>("/models") });
  const models = q.data?.models ?? [];
  const now = Date.now();
  const failed = (s: number | null) => (s == null ? "" : ` (échec ${ago(new Date(now - s * 1000).toISOString(), new Date(now))})`);
  return (
    <Field label="Modèle" help="Utilisé pour les réponses de cet espace. Tous les modèles proposés sont gratuits.">
      <span className="sel">
        <select aria-label="Modèle de l'espace" value={value} onChange={(e) => onChange(e.target.value)}>
          <option value="">Automatique</option>
          {value && !models.some((m) => m.id === value) && <option value={value}>{shortModel(value)}</option>}
          {models.map((m) => <option key={m.id} value={m.id}>{m.label + failed(m.failed_seconds)}</option>)}
        </select>
        <Ic icon={ChevronDown} />
      </span>
      {q.isError && <div className="sm err-text" style={{ marginTop: 4 }}>La liste des modèles n'a pas pu être chargée.</div>}
      {q.data && !q.data.ready && <div className="sm warn-text" style={{ marginTop: 4 }}>Aucun modèle n'est prêt&nbsp;: l'administrateur doit ajouter une clé.</div>}
    </Field>
  );
}

function WorkspaceSection({ ws }: { ws: number }) {
  const qc = useQueryClient();
  const nav = useNavigate();
  const signedIn = useSignedIn();
  const q = useQuery({ queryKey: ["v2", "workspace", ws], queryFn: () => api.get<KnowledgeBase>(`/workspaces/${ws}`) });
  const kb = q.data;
  const [form, setForm] = useState<{ name: string; description: string; prompt: string; model: string } | null>(null);
  const [deleting, setDeleting] = useState(false);
  useEffect(() => {
    if (kb) setForm({ name: kb.name, description: kb.description ?? "", prompt: kb.system_prompt ?? "", model: kb.chat_model ?? "" });
  }, [kb]);
  if (q.isError) return <div className="notice err">Cet espace n'a pas pu être chargé.</div>;
  if (!form || !kb) return <Ic icon={Loader2} className="spin" />;
  const role = kb.role ?? "viewer";
  const owner = role === "owner";
  const editor = owner || role === "editor";
  const dirty =
    form.name !== kb.name || form.description !== (kb.description ?? "") || form.prompt !== (kb.system_prompt ?? "") || form.model !== (kb.chat_model ?? "");

  const save = async () => {
    const body: Record<string, unknown> = { name: form.name.trim(), description: form.description, system_prompt: form.prompt };
    if (owner) body.chat_model = form.model;
    try {
      await api.put(`/workspaces/${ws}`, body);
      await Promise.all([
        qc.invalidateQueries({ queryKey: ["v2", "workspace", ws] }),
        qc.invalidateQueries({ queryKey: qk.workspaces }),
      ]);
      toast.success("Espace enregistré");
    } catch (e) {
      toast.error(errText(e, "L'espace n'a pas pu être enregistré"));
    }
  };
  const drop = async () => {
    try {
      await api.delete(`/workspaces/${ws}`);
      toast.success("Espace supprimé");
      nav("/");
      await qc.invalidateQueries({ queryKey: qk.workspaces });
    } catch (e) {
      toast.error(errText(e, "L'espace n'a pas pu être supprimé"));
    }
  };

  return (
    <>
      {!editor && <div className="notice sm" style={{ marginBottom: 8 }}>Vous pouvez consulter cet espace&nbsp;; ses propriétaires en changent les paramètres.</div>}
      <Field label="Nom">
        <input className="input" aria-label="Nom de l'espace" value={form.name} maxLength={255} disabled={!editor} onChange={(e) => setForm({ ...form, name: e.target.value })} />
      </Field>
      <Field label="Description" help="Affichée sur la page d'accueil.">
        <textarea className="input" aria-label="Description de l'espace" rows={3} value={form.description} disabled={!editor} onChange={(e) => setForm({ ...form, description: e.target.value })} />
      </Field>
      <Field label="Consignes" help="Ajoutées à chaque question de cet espace, par exemple le ton ou le public visé. Les réponses viennent toujours de vos documents.">
        <textarea className="input" aria-label="Consignes de l'espace" rows={4} maxLength={4000} value={form.prompt} disabled={!editor} onChange={(e) => setForm({ ...form, prompt: e.target.value })} />
      </Field>
      {owner && <ModelField value={form.model} onChange={(model) => setForm({ ...form, model })} />}
      {editor && (
        <div className="savebar">
          <button className="btn pri" disabled={!dirty || !form.name.trim()} onClick={save}>Enregistrer</button>
          {dirty && <span className="sm t2">Modifications non enregistrées</span>}
        </div>
      )}
      <Field label="Accès" help={`Votre rôle\u00a0: ${ROLE_LABEL[role].toLowerCase()}.`}>
        <span className="sm t2">
          {ws === HOME
            ? "Espace commun\u00a0: tous les comptes peuvent y ajouter des documents, et les visiteurs peuvent les consulter. Il ne peut pas être supprimé."
            : "Espace privé\u00a0: seuls ses membres peuvent le voir."}
        </span>
      </Field>
      {owner && signedIn && <MembersField ws={ws} />}
      {owner && ws !== HOME && (
        <Field label="Supprimer l'espace" help="Cette action est définitive.">
          <button className="btn sec dangerous" onClick={() => setDeleting(true)}><Ic icon={Trash2} />Supprimer l'espace</button>
        </Field>
      )}
      {deleting && (
        <ConfirmDialog
          title={`Supprimer «\u00a0${kb.name}\u00a0»\u00a0?`}
          body="L'espace, ses documents et ses conversations seront supprimés pour tous ses membres. Cette action est définitive."
          action="Supprimer"
          onClose={() => setDeleting(false)}
          onConfirm={() => void drop()}
        />
      )}
    </>
  );
}

// ---------------------------------------------------------------------------

export function SettingsPage({ ws }: { ws: number }) {
  const [sp, setSp] = useSearchParams();
  const s = sectionOf(sp.get("s"));
  const wsName = useWorkspaceList().data?.find((w) => w.id === ws)?.name ?? "Espace";
  const go = (id: Section) => {
    const next = new URLSearchParams(sp);
    next.set("s", id);
    setSp(next, { replace: true });
  };
  const cur = SECTIONS.find((x) => x.id === s)!;
  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col setg">
          <nav className="setnav min-w-0" aria-label="Sections des paramètres">
            <h1 className="ph1 w-full" style={{ margin: "0 0 16px 8px" }}>Paramètres</h1>
            {SECTIONS.map((x) => (
              <button key={x.id} className={`nav ${s === x.id ? "on" : ""}`} aria-current={s === x.id ? "page" : undefined} onClick={() => go(x.id)}>
                <Ic icon={x.icon} />
                <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{x.id === "workspace" ? wsName : x.label}</span>
              </button>
            ))}
          </nav>
          <section className="setbody" aria-labelledby="set-h">
            <h2 id="set-h" className="ph2" style={{ marginBottom: 8 }}>{cur.id === "workspace" ? `Espace · ${wsName}` : cur.label}</h2>
            {s === "account" && <AccountSection />}
            {s === "appearance" && <AppearanceSection />}
            {s === "notifications" && <NotificationsSection />}
            {s === "usage" && <UsageSection />}
            {s === "workspace" && <WorkspaceSection key={ws} ws={ws} />}
          </section>
        </div>
      </div>
    </main>
  );
}
