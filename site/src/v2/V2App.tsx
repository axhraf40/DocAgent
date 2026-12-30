/**
 * La page entière : navigation, contenu et volet de source. Sous 1280 px le
 * volet passe par-dessus la page ; sous 768 px la navigation devient un tiroir.
 *
 *   /                       Accueil
 *   /w/:ws                  Nouvelle conversation
 *   /w/:ws/c/:chatId        Conversation
 *   /w/:ws/documents        Documents
 *   /w/:ws/compare          Comparaison
 *   /w/:ws/prompts          Questions enregistrées et fréquentes
 *   /w/:ws/skills           Compétences (?edit=new|<id> ouvre l'éditeur)
 *   /w/:ws/tools            Outils connectés (serveurs MCP)
 *   /w/:ws/marketplace      Catalogue de compétences et de connecteurs
 *   /w/:ws/settings         Paramètres (?s=account|appearance|notifications|usage|workspace)
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { useLocation, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { Menu as MenuIcon, Plus } from "lucide-react";
import { useThemeStore } from "@/stores/useThemeStore";
import { useGuest } from "@/stores/authStore";
import { ComparePage } from "./Compare";
import { MembersOnly, MissingSpace } from "./Visitor";
import { Ic, LEVEL, useLayer } from "./ui";
import { ContextPane } from "./Pane";
import { Palette } from "./Palette";
import { HoverPopover } from "./Popover";
import { Sidebar } from "./Sidebar";
import { ChatPage, DocumentsPage, HomePage, countOpen } from "./pages";
import { SettingsPage } from "./Settings";
import { PromptsPage } from "./Prompts";
import { SkillsPage } from "./Skills";
import { ToolsPage } from "./Tools";
import { MarketplacePage } from "./Marketplace";
import { useThread } from "./ctx";
import { useChats, useDocuments, useWorkspaceList } from "./data";
import { useLoadPreferences } from "./prefs";
import { useLiveNotifications } from "./live";
import { useStream } from "./stream";
import "./v2.css";

const SB_KEY = "docagent_sidebar";
const PANE_KEY = "docagent_pane";

const TITLES: Record<string, string> = {
  home: "Accueil", new: "Nouvelle conversation", c: "Conversation", documents: "Documents", compare: "Comparaison",
  prompts: "Questions", skills: "Compétences", tools: "Outils connectés", marketplace: "Catalogue", settings: "Paramètres",
};

/** Pages réservées aux comptes, et ce qu'un visiteur y lit. */
const MEMBERS: Record<string, string> = {
  compare: "Avec un compte, comparez pour une même question la réponse de l'agent multimodal et celle d'une recherche sur le texte seul.",
  prompts: "Avec un compte, gardez vos questions utiles et retrouvez celles que vous posez souvent.",
  skills: "Avec un compte, écrivez vos consignes une fois, puis réutilisez-les dans vos questions.",
  tools: "Avec un compte, reliez l'assistant à des outils extérieurs et choisissez ce qu'il peut utiliser.",
  marketplace: "Avec un compte, ajoutez des compétences et des connecteurs prêts à l'emploi.",
  settings: "Avec un compte, réglez l'affichage, les notifications et vos espaces.",
};

function useWidth() {
  const [w, setW] = useState(() => window.innerWidth);
  useEffect(() => {
    const on = () => setW(window.innerWidth);
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);
  return w;
}

export function V2Shell() {
  const params = useParams();
  const loc = useLocation();
  const nav = useNavigate();
  const [sp, setSp] = useSearchParams();
  const theme = useThemeStore((s) => s.theme);
  const guest = useGuest();
  const W = useWidth();

  const ws = params.ws ? Number(params.ws) : null;
  const chatId = params.chatId ? Number(params.chatId) : null;
  const section = !ws ? "home" : loc.pathname.endsWith("/documents") ? "documents" : loc.pathname.endsWith("/compare") ? "compare" : loc.pathname.endsWith("/prompts") ? "prompts" : loc.pathname.endsWith("/skills") ? "skills" : loc.pathname.endsWith("/tools") ? "tools" : loc.pathname.endsWith("/marketplace") ? "marketplace" : loc.pathname.endsWith("/settings") ? "settings" : chatId ? "c" : "new";
  const src = sp.get("src");
  const tab = sp.get("tab") || "source";

  // documents and chats of the open workspace, shared with the pane and popover
  const docs = useDocuments(ws);
  const chats = useChats(ws);
  const setThread = useThread((s) => s.set);
  const docMap = useMemo(() => new Map((docs.data ?? []).map((d) => [d.id, d])), [docs.data]);
  useEffect(() => setThread({ ws, docs: docMap }), [ws, docMap, setThread]);
  useEffect(() => {
    if (section !== "c" && section !== "new" && section !== "compare") setThread({ messages: [] });
  }, [section, setThread]);

  // preferences and the live notification stream (08 §11)
  useLoadPreferences();
  const wsList = useWorkspaceList();
  useLiveNotifications(ws, wsList.data?.[0]?.id ?? null);

  // theme: on the v2 root and on <html> (scrollbars, toasts, charts)
  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    document.documentElement.classList.toggle("dark", theme === "dark");
  }, [theme]);

  // ---- pane (?src=&tab=) ----
  const setPane = useCallback(
    (ref: string | null, t?: string) => {
      const next = new URLSearchParams(sp);
      if (ref) next.set("src", ref);
      else next.delete("src");
      if (t && ref) next.set("tab", t);
      else next.delete("tab");
      setSp(next, { replace: !!sp.get("src") && !!ref });
    },
    [sp, setSp],
  );
  const openRef = useCallback(
    (ref: string) => {
      countOpen();
      setPane(ref, "source");
    },
    [setPane],
  );

  // a live answer saved under a new id: keep the open ref pointing at it
  const renamed = useStream((s) => s.renamed);
  useEffect(() => {
    if (!src) return;
    const m = /^([ts]:)(.+)\/([^/]+)$/.exec(src);
    if (m && renamed[m[2]]) setPane(`${m[1]}${renamed[m[2]]}/${m[3]}`, tab);
  }, [src, renamed, tab, setPane]);

  // the pane is for chats and documents only
  const paneOpen = !!src && (section === "c" || section === "new" || section === "documents" || section === "compare");

  // clicks and Enter on traced numbers and chips open the pane
  useEffect(() => {
    const sel = ".v2 .thread [data-ref], .v2 .pane-b [data-ref]";
    const click = (e: MouseEvent) => {
      const el = (e.target as HTMLElement).closest<HTMLElement>(sel);
      if (!el) return;
      e.preventDefault();
      openRef(el.dataset.ref!);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      const el = (e.target as HTMLElement).closest<HTMLElement>(".v2 .thread .tn[data-ref]");
      if (!el) return;
      e.preventDefault();
      openRef(el.dataset.ref!);
    };
    document.addEventListener("click", click);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("click", click);
      document.removeEventListener("keydown", key);
    };
  }, [openRef]);

  // mark the anchor of the open ref
  useEffect(() => {
    const els = document.querySelectorAll<HTMLElement>(".v2 .thread [data-ref]");
    els.forEach((e) => e.classList.toggle("on", e.dataset.ref === src));
  });

  // ---- palette and shortcuts ----
  const [palette, setPalette] = useState(false);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((p) => !p);
      }
      if (mod && e.shiftKey && e.key.toLowerCase() === "o" && ws) {
        e.preventDefault();
        nav(`/w/${ws}`);
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [nav, ws]);

  // ---- layout ----
  const [sbUser, setSbUser] = useState<"auto" | "mini" | "full">(() => (localStorage.getItem(SB_KEY) as "mini" | "full") || "auto");
  const setSb = (v: "mini" | "full") => (localStorage.setItem(SB_KEY, v), setSbUser(v));
  const [want, setWant] = useState(() => Number(localStorage.getItem(PANE_KEY)) || 560);
  const overlay = W < 1280;
  const phone = W < 768;
  const mini = sbUser === "mini" || overlay || (paneOpen && W < 1600 && sbUser !== "full");
  const sbW = mini ? 56 : 260;
  const pw = phone ? W : overlay ? Math.min(want, W - 56 - 48) : Math.max(480, Math.min(720, want, W - sbW - 640));

  const grip = (e: React.PointerEvent) => {
    e.preventDefault();
    const move = (ev: PointerEvent) => setWant(Math.max(400, Math.min(900, window.innerWidth - ev.clientX)));
    const up = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      localStorage.setItem(PANE_KEY, String(Math.max(400, Math.min(900, window.innerWidth - ev.clientX))));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  // tiroir du téléphone : se ferme quand la page change
  const [drawer, setDrawer] = useState(false);
  useEffect(() => setDrawer(false), [loc.pathname]);
  useLayer(phone && drawer, LEVEL.pane, () => setDrawer(false));

  // titre de l'onglet
  const chatTitle = chats.data?.find((c) => c.id === chatId)?.title;
  useEffect(() => {
    document.title = `DocAgent · ${(section === "c" && chatTitle) || TITLES[section]}`;
  }, [section, chatTitle]);

  let main;
  if (section === "home") main = <HomePage />;
  else if (wsList.isSuccess && !wsList.data.some((w) => w.id === ws)) main = <MissingSpace onHome={() => nav("/")} />;
  else if (guest && MEMBERS[section]) main = <MembersOnly title={TITLES[section]} text={MEMBERS[section]} />;
  else if (section === "compare") main = <ComparePage key={ws!} ws={ws!} />;
  else if (section === "documents")
    main = <DocumentsPage ws={ws!} selected={src?.startsWith("d:") ? Number(src.slice(2)) : null} onSelect={(id) => setPane(`d:${id}`, "source")} onClose={() => setPane(null)} />;
  else if (section === "prompts") main = <PromptsPage ws={ws!} />;
  else if (section === "skills") main = <SkillsPage ws={ws!} />;
  else if (section === "tools") main = <ToolsPage ws={ws!} />;
  else if (section === "marketplace") main = <MarketplacePage ws={ws!} />;
  else if (section === "settings") main = <SettingsPage ws={ws!} />;
  else main = <ChatPage key={`${ws}:${chatId ?? "new"}`} ws={ws!} chatId={chatId} />;

  return (
    <div className={`v2 ${phone ? "phone" : ""}`} data-theme={theme}>
      <div className="app">
        {phone && (
          <div className="topbar">
            <button className="ib" aria-label="Ouvrir le menu" title="Menu" aria-expanded={drawer} onClick={() => setDrawer(true)}><Ic icon={MenuIcon} /></button>
            <span className="grow" />
            {ws && section !== "new" && <button className="ib" aria-label="Nouvelle conversation" title="Nouvelle conversation" onClick={() => nav(`/w/${ws}`)}><Ic icon={Plus} /></button>}
          </div>
        )}
        {phone && drawer && <div className="scrim top" onClick={() => setDrawer(false)} />}
        {(!phone || drawer) && (
          <Sidebar
            ws={ws}
            section={section}
            chatId={chatId}
            mini={mini && !phone}
            drawer={phone}
            onCollapse={() => (phone ? setDrawer(false) : setSb("mini"))}
            onExpand={() => setSb("full")}
            onSearch={() => (setDrawer(false), setPalette(true))}
          />
        )}
        {main}
        {paneOpen && (
          <>
            {overlay && <div className="scrim" onClick={() => setPane(null)} />}
            <section className={`pane ${overlay ? "overlay" : ""}`} style={{ width: pw }} aria-label="Source">
              <ContextPane
                src={src!}
                tab={tab}
                onTab={(t) => setPane(src, t)}
                onClose={() => setPane(null)}
                onNav={(ref, t) => setPane(ref, t ?? "source")}
              />
              <div className="grip" onPointerDown={grip} aria-hidden />
            </section>
          </>
        )}
      </div>
      <HoverPopover onOpen={openRef} />
      {palette && <Palette ws={ws} onClose={() => setPalette(false)} onOpenDoc={(id) => nav(`/w/${ws}/documents?src=d:${id}&tab=source`)} />}
    </div>
  );
}
