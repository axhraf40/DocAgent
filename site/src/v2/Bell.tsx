/**
 * La cloche et le panneau des notifications. La pastille compte ce qui est
 * nouveau depuis la dernière ouverture ; chaque notification reste non lue
 * jusqu'à un clic, ou jusqu'à « Tout marquer comme lu ».
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle, AlertTriangle, Bell, CheckCheck, CheckCircle2, Circle, Info, Loader2, Settings, Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { api } from "@/lib/api";
import { useGuest } from "@/stores/authStore";
import { Ic, LEVEL, useLayer } from "./ui";
import { plural } from "./usage";
import { ago, badgeText, groupByDay, resolveLink, useNotify, type Counts, type Level, type Listing, type Notification } from "./notify";

export const listKey = (unread: boolean) => ["v2", "notifications", unread] as const;
const PAGE = 30;

const ICON: Record<Level, typeof Info> = { info: Info, success: CheckCircle2, warning: AlertTriangle, error: AlertCircle };

function useList(unread: boolean, enabled: boolean) {
  return useInfiniteQuery({
    queryKey: listKey(unread),
    queryFn: ({ pageParam }) =>
      api.get<Listing>(`/notifications?limit=${PAGE}${unread ? "&unread=true" : ""}${pageParam ? `&before=${pageParam}` : ""}`),
    initialPageParam: 0,
    getNextPageParam: (last) => (last.more && last.items.length ? last.items[last.items.length - 1].id : undefined),
    enabled,
  });
}

export function NotificationPanel({
  ws, fallbackWs, anchor, onClose,
}: {
  ws: number | null; fallbackWs: number | null; anchor: HTMLElement; onClose: () => void;
}) {
  const nav = useNavigate();
  const qc = useQueryClient();
  const ref = useRef<HTMLDivElement>(null);
  const [unreadOnly, setUnreadOnly] = useState(false);
  const version = useNotify((s) => s.version);
  const unread = useNotify((s) => s.unread);
  const setCounts = useNotify((s) => s.setCounts);
  const q = useList(unreadOnly, true);
  const [pos, setPos] = useState<{ left: number; top: number }>({ left: -9999, top: -9999 });
  useLayer(true, LEVEL.menu, onClose);

  // une notification arrive pendant que le panneau est ouvert
  useEffect(() => {
    if (version) void qc.invalidateQueries({ queryKey: ["v2", "notifications"] });
  }, [version, qc]);

  // la cloche est ouverte : plus rien n'est nouveau
  useEffect(() => {
    api.post<Counts>("/notifications/seen").then(setCounts).catch(() => undefined);
  }, [setCounts]);

  useLayoutEffect(() => {
    const r = anchor.getBoundingClientRect();
    const w = Math.min(400, innerWidth - 16);
    const left = Math.max(8, Math.min(r.left, innerWidth - w - 8));
    setPos({ left, top: Math.max(8, Math.min(r.bottom + 6, innerHeight - 200)) });
  }, [anchor]);

  useEffect(() => {
    const down = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node) && !anchor.contains(e.target as Node)) onClose();
    };
    document.addEventListener("mousedown", down);
    return () => document.removeEventListener("mousedown", down);
  }, [anchor, onClose]);

  const refresh = () => qc.invalidateQueries({ queryKey: ["v2", "notifications"] });
  const read = async (ids: number[] | null, value = true) => {
    try {
      const r = await api.post<Counts & { changed: number }>("/notifications/read", { ids, read: value });
      setCounts(r);
      await refresh();
    } catch (e) {
      toast.error((e as Error).message || "Les notifications n'ont pas pu être modifiées");
    }
  };
  const remove = async (id: number) => {
    try {
      await api.delete(`/notifications/${id}`);
      await refresh();
      const c = await api.get<Counts>("/notifications/counts");
      setCounts(c);
    } catch (e) {
      toast.error((e as Error).message || "La notification n'a pas pu être supprimée");
    }
  };
  const open = (n: Notification) => {
    if (!n.read) void read([n.id]);
    const to = resolveLink(n.link, ws, fallbackWs);
    if (to) {
      onClose();
      nav(to);
    }
  };

  const items = (q.data?.pages ?? []).flatMap((p) => p.items);
  const groups = groupByDay(items);
  const settingsWs = ws ?? fallbackWs;

  return (
    <div ref={ref} className="npanel" role="dialog" aria-label="Notifications" style={{ left: pos.left, top: pos.top }}>
      <div className="nph">
        <span className="t">Notifications</span>
        <div className="seg" role="tablist" aria-label="Afficher">
          <button role="tab" aria-selected={!unreadOnly} className={!unreadOnly ? "on" : ""} onClick={() => setUnreadOnly(false)}>Toutes</button>
          <button role="tab" aria-selected={unreadOnly} className={unreadOnly ? "on" : ""} onClick={() => setUnreadOnly(true)}>
            Non lues{unread > 0 ? ` (${unread > 99 ? "99+" : unread})` : ""}
          </button>
        </div>
        <span className="grow" />
        <button className="ib cp" title="Tout marquer comme lu" aria-label="Tout marquer comme lu" disabled={!unread} onClick={() => read(null)}>
          <Ic icon={CheckCheck} />
        </button>
        {settingsWs && (
          <button
            className="ib cp"
            title="Paramètres des notifications"
            aria-label="Paramètres des notifications"
            onClick={() => (onClose(), nav(`/w/${settingsWs}/settings?s=notifications`))}
          >
            <Ic icon={Settings} />
          </button>
        )}
      </div>
      <div className="npl">
        {q.isLoading ? (
          <div className="nempty"><Ic icon={Loader2} className="spin" /></div>
        ) : q.isError ? (
          <div className="nempty">Les notifications n'ont pas pu être chargées.</div>
        ) : !items.length ? (
          <div className="nempty">{unreadOnly ? "Tout est lu." : "Aucune notification."}<span className="cap">Vous verrez ici les documents prêts, les erreurs, la limite du jour et les compétences à examiner.</span></div>
        ) : (
          groups.map(([g, list]) => (
            <div key={g}>
              <div className="grp">{g}</div>
              {list.map((n) => (
                <div key={n.id} className={`nitem ${n.read ? "" : "unread"} ${n.level}`} data-kind={n.kind}>
                  <button className="nmain" onClick={() => open(n)} disabled={!resolveLink(n.link, ws, fallbackWs) && n.read}>
                    <Ic icon={ICON[n.level] ?? Info} className={`nlv ${n.level}`} />
                    <span className="nbody">
                      <span className="nt">{n.title}</span>
                      {n.body && <span className="nb">{n.body}</span>}
                      <span className="nmeta">{ago(n.created_at)}</span>
                    </span>
                  </button>
                  <span className="nact">
                    <button
                      className="ib cp"
                      title={n.read ? "Marquer comme non lue" : "Marquer comme lue"}
                      aria-label={n.read ? `Marquer «\u00a0${n.title}\u00a0» comme non lue` : `Marquer «\u00a0${n.title}\u00a0» comme lue`}
                      onClick={() => read([n.id], !n.read)}
                    >
                      <Ic icon={n.read ? Circle : CheckCircle2} />
                    </button>
                    <button className="ib cp" title="Supprimer" aria-label={`Supprimer «\u00a0${n.title}\u00a0»`} onClick={() => remove(n.id)}>
                      <Ic icon={Trash2} />
                    </button>
                  </span>
                  {!n.read && <span className="ndot" aria-label="Non lue" />}
                </div>
              ))}
            </div>
          ))
        )}
        {q.hasNextPage && (
          <button className="btn ghost cp nmore" disabled={q.isFetchingNextPage} onClick={() => q.fetchNextPage()}>
            {q.isFetchingNextPage ? "Chargement…" : "Notifications plus anciennes"}
          </button>
        )}
      </div>
    </div>
  );
}

/** La cloche : en haut du menu, ou en bouton quand il est réduit. */
export function BellButton({ ws, fallbackWs, rail }: { ws: number | null; fallbackWs: number | null; rail?: boolean }) {
  const unseen = useNotify((s) => s.unseen);
  const guest = useGuest();
  const [el, setEl] = useState<HTMLElement | null>(null);
  const badge = badgeText(unseen);
  if (guest) return null; // les notifications demandent un compte
  const label = badge ? `Notifications, ${plural(unseen, "nouvelle")}` : "Notifications";
  return (
    <>
      <button
        className={`${rail ? "nav" : "ib"} bell ${el ? "on" : ""}`}
        aria-haspopup="dialog"
        aria-expanded={!!el}
        aria-label={label}
        title={label}
        onClick={(e) => setEl(el ? null : e.currentTarget)}
      >
        <Ic icon={Bell} />
        {badge && <span className="bdg" aria-hidden>{badge}</span>}
      </button>
      {el && <NotificationPanel ws={ws} fallbackWs={fallbackWs} anchor={el} onClose={() => setEl(null)} />}
    </>
  );
}
