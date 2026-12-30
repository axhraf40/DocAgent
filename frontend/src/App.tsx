import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import Chat from "./components/Chat";
import Sidebar from "./components/Sidebar";
import type { DocumentInfo, Health } from "./types";

export default function App() {
  const [docs, setDocs] = useState<DocumentInfo[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [health, setHealth] = useState<Health | null>(null);
  const [backendDown, setBackendDown] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setDocs(await api.listDocuments());
      setBackendDown(false);
    } catch {
      setBackendDown(true);
    }
  }, []);

  useEffect(() => {
    refresh();
    api.health().then(setHealth).catch(() => setBackendDown(true));
  }, [refresh]);

  // Poll while a document is being processed.
  useEffect(() => {
    if (!docs.some((d) => d.status === "processing")) return;
    const t = setInterval(refresh, 2000);
    return () => clearInterval(t);
  }, [docs, refresh]);

  return (
    <div className="layout">
      <Sidebar docs={docs} selected={selected} setSelected={setSelected} refresh={refresh} health={health} />
      <main className="main">
        {backendDown && <div className="banner error">Backend unreachable. Start it with <code>uvicorn app.main:app --reload</code> in <code>backend/</code>.</div>}
        {health && !health.api_key_set && <div className="banner warn">No OpenRouter key: add <code>OPENROUTER_API_KEY</code> to <code>backend/.env</code>.</div>}
        <Chat docIds={selected.size ? [...selected] : null} hasDocs={docs.some((d) => d.status === "ready")} />
      </main>
    </div>
  );
}
