/**
 * Notifications en direct : un seul flux pour toute l'application. Une
 * nouvelle notification rafraîchit les listes concernées et affiche un
 * message, sauf si la personne les a coupés.
 */
import { useEffect, useRef } from "react";
import { useNavigate } from "react-router-dom";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { qk } from "./data";
import { resolveLink, startNotifications, type Notification } from "./notify";
import { usePrefs, useSignedIn } from "./prefs";

export interface ToastApi {
  (title: string, opts?: object): unknown;
  success: (title: string, opts?: object) => unknown;
  warning: (title: string, opts?: object) => unknown;
  error: (title: string, opts?: object) => unknown;
}

/** Ce que fait une notification à son arrivée ; à part pour les tests. */
export function onArrival(
  n: Notification,
  deps: { qc: QueryClient; toast: ToastApi; go: (to: string) => void; ws: number | null; fallbackWs: number | null },
) {
  void deps.qc.invalidateQueries({ queryKey: ["v2", "notifications"] });
  if (n.workspace_id && (n.kind === "ingest.done" || n.kind === "ingest.failed"))
    void deps.qc.invalidateQueries({ queryKey: qk.documents(n.workspace_id) });
  if (n.kind === "mcp.changed" && n.workspace_id) void deps.qc.invalidateQueries({ queryKey: qk.mcp(n.workspace_id) });
  if (n.kind.startsWith("catalog.")) void deps.qc.invalidateQueries({ queryKey: ["v2", "catalog"] });
  if (n.kind === "budget") void deps.qc.invalidateQueries({ queryKey: ["v2", "budget"] });
  if (!usePrefs.getState().ui.toasts) return;
  const to = resolveLink(n.link, deps.ws, deps.fallbackWs);
  const opts = {
    id: `notification-${n.id}`,
    description: n.body ?? undefined,
    action: to ? { label: "Ouvrir", onClick: () => deps.go(to) } : undefined,
  };
  const fn = n.level === "error" ? deps.toast.error : n.level === "warning" ? deps.toast.warning : n.level === "success" ? deps.toast.success : deps.toast;
  fn(n.title, opts);
}

export function useLiveNotifications(ws: number | null, fallbackWs: number | null) {
  const qc = useQueryClient();
  const nav = useNavigate();
  const signedIn = useSignedIn();
  // les dernières valeurs, sans relancer le flux quand elles changent
  const ref = useRef({ ws, fallbackWs, nav });
  ref.current = { ws, fallbackWs, nav };
  useEffect(() => {
    if (!signedIn) return;
    return startNotifications({
      onNotification: (n) =>
        onArrival(n, { qc, toast: toast as unknown as ToastApi, go: (to) => ref.current.nav(to), ws: ref.current.ws, fallbackWs: ref.current.fallbackWs }),
    });
  }, [qc, signedIn]);
}
