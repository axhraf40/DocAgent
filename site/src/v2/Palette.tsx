/** Palette Ctrl+K: jump to a chat, document or workspace, run an action, or put a
 *  saved prompt or frequent question in the composer of a new chat (08 §F2). */
import { plainText } from "./markdown";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Bookmark, FileText, Folder, Moon, MessageSquare, Plus, Repeat, Search, Upload } from "lucide-react";
import { useThemeStore } from "@/stores/useThemeStore";
import { useChats, useDocuments, useMarkPromptUsed, usePromptLibrary, useWorkspaceList } from "./data";
import { useDraft } from "./library";
import { count, fold, shortcut } from "./text";
import { Ic, LEVEL, useLayer, when } from "./ui";

interface Cmd {
  g: string;
  icon: typeof Search;
  t: string;
  m: string;
  run: () => void;
  /** More text to search than the title (a saved prompt's text under its name). */
  k?: string;
}

export function Palette({ ws, onClose, onOpenDoc }: { ws: number | null; onClose: () => void; onOpenDoc: (id: number) => void }) {
  const nav = useNavigate();
  const toggleTheme = useThemeStore((s) => s.toggleTheme);
  const chats = useChats(ws);
  const docs = useDocuments(ws);
  const wsList = useWorkspaceList();
  const lib = usePromptLibrary(ws);
  const used = useMarkPromptUsed(ws ?? 0);
  const put = useDraft((s) => s.put);
  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  useLayer(true, LEVEL.dialog, onClose);

  const all: Cmd[] = useMemo(() => {
    const go = (path: string) => () => nav(path);
    const out: Cmd[] = [];
    for (const c of chats.data ?? []) out.push({ g: "Conversations", icon: MessageSquare, t: c.title, m: when(c.updated_at), run: go(`/w/${ws}/c/${c.id}`) });
    for (const d of docs.data ?? []) out.push({ g: "Documents", icon: FileText, t: d.display_name, m: d.file_type.toUpperCase(), run: () => onOpenDoc(d.id) });
    if (ws) {
      const ask = (text: string) => () => (put(text), nav(`/w/${ws}`));
      for (const p of lib.data?.saved ?? [])
        out.push({ g: "Questions enregistrées", icon: Bookmark, t: p.title || plainText(p.text), m: "", run: () => (used.mutate(p.id), ask(p.text)()), k: p.text });
      for (const f of lib.data?.frequent ?? [])
        out.push({ g: "Questions fréquentes", icon: Repeat, t: f.text, m: `${f.count}×`, run: ask(f.text) });
    }
    for (const w of wsList.data ?? []) out.push({ g: "Espaces", icon: Folder, t: w.name, m: count(w.document_count, "document"), run: go(`/w/${w.id}`) });
    if (ws) {
      out.push({ g: "Actions", icon: Plus, t: "Nouvelle conversation", m: shortcut("O", true), run: go(`/w/${ws}`) });
      out.push({ g: "Actions", icon: Upload, t: "Ajouter des documents", m: "", run: go(`/w/${ws}/documents`) });
    }
    out.push({ g: "Actions", icon: Moon, t: "Changer de thème", m: "", run: toggleTheme });
    return out;
  }, [chats.data, docs.data, wsList.data, lib.data, ws, nav, onOpenDoc, toggleTheme, put, used]);

  const list = useMemo(() => {
    const v = fold(q);
    if (!v) {
      // a short list: recent chats, three prompts and three frequent questions, the rest
      const n: Record<string, number> = {};
      const cap: Record<string, number> = { Conversations: 6, "Questions enregistrées": 3, "Questions fréquentes": 3 };
      return all.filter((c) => (n[c.g] = (n[c.g] ?? 0) + 1) <= (cap[c.g] ?? Infinity));
    }
    return all.filter((c) => fold(`${c.t} ${c.k ?? ""}`).includes(v) || fold(c.g).includes(v));
  }, [all, q]);

  const run = (c: Cmd | undefined) => {
    if (!c) return;
    onClose();
    c.run();
  };

  let last = "";
  return (
    <>
      <div className="ovl" onClick={onClose} />
      <div className="cmdk" role="dialog" aria-label="Rechercher">
        <div className="in">
          <Ic icon={Search} big className="t3" />
          <input
            autoFocus
            aria-label="Rechercher"
            placeholder="Conversation, document, question ou action"
            autoComplete="off"
            value={q}
            onChange={(e) => (setQ(e.target.value), setSel(0))}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                const n = list.length || 1;
                setSel((s) => (s + (e.key === "ArrowDown" ? 1 : -1) + n) % n);
              }
              if (e.key === "Enter") run(list[sel]);
            }}
          />
          <span className="badge">Échap</span>
        </div>
        <div className="res" role="listbox">
          {list.length === 0 && <div style={{ padding: 24, textAlign: "center" }} className="t2">Aucun résultat. Essayez le nom d'un document ou d'une conversation.</div>}
          {list.map((c, i) => {
            const head = c.g !== last ? <div className="mhd">{c.g}</div> : null;
            last = c.g;
            return (
              <div key={`${c.g}-${i}`}>
                {head}
                <button ref={i === sel ? (el) => el?.scrollIntoView?.({ block: "nearest" }) : undefined} className={`it ${i === sel ? "on" : ""}`} role="option" aria-selected={i === sel} onMouseEnter={() => setSel(i)} onClick={() => run(c)}>
                  <Ic icon={c.icon} className="t2" />
                  <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{c.t}</span>
                  <span className="m">{c.m}</span>
                </button>
              </div>
            );
          })}
        </div>
        <div className="foot cap">
          <span>↑↓ pour choisir</span>
          <span>Entrée pour ouvrir</span>
        </div>
      </div>
    </>
  );
}
