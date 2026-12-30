/**
 * Sidebar (02 §4): workspace switcher, New chat, Search, Documents, chats
 * grouped by last activity, Settings and the account menu. Collapses to a
 * 56px rail (user choice, or when the context pane needs the room).
 */
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";
import {
  Bookmark, ChevronDown, Columns2, FileText, Folder, Home, Loader2, LogIn, LogOut, MessageSquare, Moon, MoreHorizontal,
  PanelLeft, Pencil, Plug, Plus, Search, Settings, Sparkles, Store, Sun, Trash2, UserPlus,
} from "lucide-react";
import { toast } from "sonner";
import { api } from "@/lib/api";
import icon from "@/icon.svg";
import { accountUrl, useAuthStore, useGuest } from "@/stores/authStore";
import { useThemeStore } from "@/stores/useThemeStore";
import type { KnowledgeBase } from "@/types";
import { qk, useChats, useDeleteChat, useDocuments, useRenameChat, useWorkspaceList } from "./data";
import { useStream } from "./stream";
import { BellButton } from "./Bell";
import { Logo } from "./Logo";
import { count, messageOf, shortcut } from "./text";
import { ConfirmDialog, Ic, MenuButton, PromptDialog, groupOf, type MenuItem } from "./ui";
import type { Chat } from "./types";

const GROUPS = ["Aujourd'hui", "Hier", "7 derniers jours", "30 derniers jours", "Plus ancien"];

export function initials(name: string): string {
  const p = name.trim().split(/\s+/).filter(Boolean);
  return ((p[0]?.[0] ?? "") + (p.length > 1 ? p[p.length - 1][0] : p[0]?.[1] ?? "")).toUpperCase() || "D";
}

async function signOut() {
  try {
    await api.post("/auth/logout");
    window.location.assign("/");
  } catch (e) {
    toast.error(messageOf(e, "La déconnexion a échoué."));
  }
}

function useAccountItems(ws: number | null): (MenuItem | "sep")[] {
  const { theme, setTheme } = useThemeStore();
  const guest = useGuest();
  const nav = useNavigate();
  const dark = theme === "dark";
  const themeItem: MenuItem = { label: dark ? "Thème clair" : "Thème sombre", icon: dark ? Sun : Moon, onSelect: () => setTheme(dark ? "light" : "dark") };
  if (guest)
    return [
      { label: "Se connecter", icon: LogIn, onSelect: () => window.location.assign(accountUrl("login")) },
      { label: "Créer un compte", icon: UserPlus, onSelect: () => window.location.assign(accountUrl("signup")) },
      "sep",
      themeItem,
    ];
  return [
    themeItem,
    ...(ws ? [{ label: "Paramètres", icon: Settings, onSelect: () => nav(`/w/${ws}/settings`) }] : []),
    "sep",
    { label: "Se déconnecter", icon: LogOut, onSelect: () => void signOut() },
  ];
}

function AccountButton({ mini, ws }: { mini: boolean; ws: number | null }) {
  const user = useAuthStore((s) => s.user);
  const guest = useGuest();
  const name = guest ? "Visiteur" : user?.name || user?.email || "Compte";
  const detail = guest ? "Sans compte" : user?.name ? user.email : "";
  return (
    <MenuButton className="user" label="Compte" items={useAccountItems(ws)} up width={240}>
      <span className="av">{initials(name)}</span>
      {!mini && (
        <>
          <span style={{ flex: 1, minWidth: 0 }}>
            <span className="ell" style={{ fontSize: 14, fontWeight: 500 }}>{name}</span>
            {detail && <span className="cap ell">{detail}</span>}
          </span>
          <Ic icon={MoreHorizontal} className="t3" />
        </>
      )}
    </MenuButton>
  );
}

function ChatRow({ ws, chat, on }: { ws: number; chat: Chat; on: boolean }) {
  const nav = useNavigate();
  const running = useStream((s) => !!s.live[String(chat.id)]?.answer.streaming);
  const rename = useRenameChat(ws);
  const del = useDeleteChat(ws);
  const guest = useGuest();
  const [dlg, setDlg] = useState<"rename" | "delete" | null>(null);
  return (
    <div className="row ci-row" style={{ gap: 0, position: "relative" }}>
      <button className={`nav ci ${on ? "on" : ""}`} title={chat.title} onClick={() => nav(`/w/${ws}/c/${chat.id}`)} aria-current={on ? "page" : undefined}>
        <span className="l">{chat.title}</span>
        {running && <span className="n"><Ic icon={Loader2} className="spin" /></span>}
      </button>
      {!guest && <MenuButton
        className="ib cp ci-more"
        label={`Actions pour ${chat.title}`}
        align="right"
        width={180}
        items={[
          { label: "Renommer", icon: Pencil, onSelect: () => setDlg("rename") },
          { label: "Supprimer", icon: Trash2, danger: true, onSelect: () => setDlg("delete") },
        ]}
      >
        <Ic icon={MoreHorizontal} />
      </MenuButton>}
      {dlg === "rename" && (
        <PromptDialog
          title="Renommer la conversation"
          label="Nom"
          initial={chat.title}
          action="Renommer"
          onClose={() => setDlg(null)}
          onSubmit={(title) => rename.mutateAsync({ id: chat.id, title }).catch((e) => toast.error((e as Error).message))}
        />
      )}
      {dlg === "delete" && (
        <ConfirmDialog
          title="Supprimer cette conversation ?"
          body={`« ${chat.title} » et ses réponses seront supprimées définitivement.`}
          action="Supprimer"
          onClose={() => setDlg(null)}
          onConfirm={() =>
            del.mutate(chat.id, {
              onSuccess: () => on && nav(`/w/${ws}`),
              onError: (e) => toast.error((e as Error).message),
            })
          }
        />
      )}
    </div>
  );
}

const PAGES = [
  { path: "documents", label: "Documents", icon: FileText },
  { path: "compare", label: "Comparaison", icon: Columns2 },
  { path: "prompts", label: "Questions", icon: Bookmark },
  { path: "skills", label: "Compétences", icon: Sparkles },
  { path: "tools", label: "Outils connectés", icon: Plug },
  { path: "marketplace", label: "Catalogue", icon: Store },
];

export function Sidebar({
  ws, section, chatId, mini, drawer, onCollapse, onExpand, onSearch,
}: {
  ws: number | null; section: string; chatId: number | null; mini: boolean;
  /** par-dessus la page, sur un téléphone */
  drawer?: boolean;
  onCollapse: () => void; onExpand: () => void; onSearch: () => void;
}) {
  const nav = useNavigate();
  const guest = useGuest();
  const qc = useQueryClient();
  const wsList = useWorkspaceList();
  const chats = useChats(ws);
  const docs = useDocuments(ws);
  const [newWs, setNewWs] = useState(false);
  const cur = wsList.data?.find((w) => w.id === ws);
  const firstWs = wsList.data?.[0]?.id ?? null;
  const docCount = docs.data?.length ?? cur?.document_count ?? 0;
  const attention = (docs.data ?? []).filter((d) => d.status === "failed").length;

  const grouped = useMemo(() => {
    const out: [string, Chat[]][] = [];
    for (const g of GROUPS) {
      const list = (chats.data ?? []).filter((c) => groupOf(c.updated_at) === g);
      if (list.length) out.push([g, list]);
    }
    return out;
  }, [chats.data]);

  const newWorkspace = (
    newWs && (
      <PromptDialog
        title="Nouvel espace"
        help="Un espace réunit des documents, des conversations et les personnes qui y ont accès."
        label="Nom"
        placeholder="Recommandations en cardiologie"
        action="Créer"
        onClose={() => setNewWs(false)}
        onSubmit={async (name) => {
          try {
            const w = await api.post<KnowledgeBase>("/workspaces", { name });
            await qc.invalidateQueries({ queryKey: qk.workspaces });
            nav(`/w/${w.id}`);
          } catch (e) {
            toast.error((e as Error).message || "L'espace n'a pas pu être créé.");
            throw e;
          }
        }}
      />
    )
  );

  if (mini) {
    return (
      <aside className="sb mini" aria-label="Navigation">
        <button className="nav" onClick={onExpand} title="Déplier le menu" aria-label="Déplier le menu"><Ic icon={PanelLeft} /></button>
        <BellButton ws={ws} fallbackWs={firstWs} rail />
        {ws ? (
          <button className="newm" onClick={() => nav(`/w/${ws}`)} title={`Nouvelle conversation (${shortcut("O", true)})`} aria-label="Nouvelle conversation"><Ic icon={Plus} /></button>
        ) : (
          !guest && <button className="newm" onClick={() => setNewWs(true)} title="Nouvel espace" aria-label="Nouvel espace"><Ic icon={Plus} /></button>
        )}
        <button className="nav" onClick={onSearch} title={`Rechercher (${shortcut("K")})`} aria-label="Rechercher"><Ic icon={Search} /></button>
        {ws ? (
          <>
            {PAGES.map((p) => (
              <button key={p.path} className={`nav ${section === p.path ? "on" : ""}`} onClick={() => nav(`/w/${ws}/${p.path}`)} title={p.label} aria-label={p.label}><Ic icon={p.icon} /></button>
            ))}
            <button className={`nav ${section === "c" ? "on" : ""}`} onClick={onExpand} title="Conversations" aria-label="Conversations"><Ic icon={MessageSquare} /></button>
          </>
        ) : (
          <button className="nav on" onClick={() => nav("/")} title="Accueil" aria-label="Accueil"><Ic icon={Home} /></button>
        )}
        <div className="grow" />
        {ws && <button className={`nav ${section === "settings" ? "on" : ""}`} onClick={() => nav(`/w/${ws}/settings`)} title="Paramètres" aria-label="Paramètres"><Ic icon={Settings} /></button>}
        <AccountButton mini ws={ws} />
        {newWorkspace}
      </aside>
    );
  }

  if (!ws) {
    return (
      <aside className={`sb ${drawer ? "drawer" : ""}`} aria-label="Navigation">
        <div className="row" style={{ width: "100%" }}>
          <div className="ws"><Logo /></div>
          <BellButton ws={ws} fallbackWs={firstWs} />
          <button className="ib" onClick={onCollapse} title="Replier le menu" aria-label="Replier le menu"><Ic icon={PanelLeft} /></button>
        </div>
        {!guest && <button className="btn lg pri newchat" onClick={() => setNewWs(true)}><Ic icon={Plus} />Nouvel espace</button>}
        <button className="nav" onClick={onSearch}><Ic icon={Search} />Rechercher<span className="n kbd">{shortcut("K")}</span></button>
        <button className="nav on" onClick={() => nav("/")}><Ic icon={Home} />Accueil</button>
        <div className="list">
          <div className="grp">Espaces</div>
          {(wsList.data ?? []).map((w) => (
            <button key={w.id} className="nav" onClick={() => nav(`/w/${w.id}`)} title={w.name}>
              <Ic icon={Folder} />
              <span className="l" style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", flex: 1 }}>{w.name}</span>
              <span className="n">{w.document_count}</span>
            </button>
          ))}
        </div>
        <AccountButton mini={false} ws={ws} />
        {newWorkspace}
      </aside>
    );
  }

  const wsItems: (MenuItem | "sep")[] = [
    ...(wsList.data ?? []).map((w) => ({ label: w.name, icon: Folder, on: w.id === ws, onSelect: () => nav(`/w/${w.id}`) })),
    "sep",
    { label: "Tous les espaces", icon: Home, onSelect: () => nav("/") },
    ...(guest ? [] : [{ label: "Nouvel espace", icon: Plus, onSelect: () => setNewWs(true) }]),
  ];

  return (
    <aside className={`sb ${drawer ? "drawer" : ""}`} aria-label="Navigation">
      <div className="row" style={{ width: "100%" }}>
        <MenuButton className="ws" label="Changer d'espace" header="Espaces" items={wsItems} width={260}>
          <img className="symbol" src={icon} alt="" />
          <span className="nm">{cur?.name ?? "Espace"}</span>
          <Ic icon={ChevronDown} className="t3" />
        </MenuButton>
        <BellButton ws={ws} fallbackWs={firstWs} />
        <button className="ib" onClick={onCollapse} title="Replier le menu" aria-label="Replier le menu"><Ic icon={PanelLeft} /></button>
      </div>
      <button className="btn lg pri newchat" onClick={() => nav(`/w/${ws}`)}>
        <Ic icon={Plus} />Nouvelle conversation{!drawer && <span className="keys">{shortcut("O", true)}</span>}
      </button>
      <button className="nav" onClick={onSearch}><Ic icon={Search} />Rechercher<span className="n kbd">{shortcut("K")}</span></button>
      {PAGES.map((p) => (
        <button key={p.path} className={`nav ${section === p.path ? "on" : ""}`} onClick={() => nav(`/w/${ws}/${p.path}`)} aria-current={section === p.path ? "page" : undefined}>
          <Ic icon={p.icon} />{p.label}
          {p.path === "documents" && (
            <span className="n">
              {attention > 0 && <span className="dot" title={`${count(attention, "document")} à vérifier`} />}
              {docCount}
            </span>
          )}
        </button>
      ))}
      <div className="list">
        {grouped.length === 0 ? (
          <>
            <div className="grp">Conversations</div>
            <div className="cap" style={{ padding: "4px 8px" }}>{chats.isLoading ? "Chargement…" : "Aucune conversation"}</div>
          </>
        ) : (
          grouped.map(([g, list]) => (
            <div key={g}>
              <div className="grp">{g}</div>
              {list.map((c) => <ChatRow key={c.id} ws={ws} chat={c} on={section === "c" && chatId === c.id} />)}
            </div>
          ))
        )}
      </div>
      <button className={`nav ${section === "settings" ? "on" : ""}`} onClick={() => nav(`/w/${ws}/settings`)}><Ic icon={Settings} />Paramètres</button>
      <AccountButton mini={false} ws={ws} />
      {newWorkspace}
    </aside>
  );
}
