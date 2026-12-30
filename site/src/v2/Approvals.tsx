/**
 * Autorisation d'un appel à un outil extérieur pendant une réponse.
 *
 * La carte montre exactement ce qui serait envoyé et à quel serveur. Rien ne
 * part avant « Autoriser », et l'absence de réponse vaut refus.
 */
import { useEffect, useState } from "react";
import { Check, Clock, Plug, ShieldAlert, X } from "lucide-react";
import { toast } from "sonner";
import { ApiError } from "@/lib/api";
import { decideCall } from "./data";
import { setApproval } from "./stream";
import { useThread } from "./ctx";
import { Ic } from "./ui";
import type { Approval, V2Message } from "./types";

const ARGS_SHOWN = 4000;

/** « 1:05 » à partir de secondes. */
export function clock(s: number): string {
  const v = Math.max(0, Math.ceil(s));
  return `${Math.floor(v / 60)}:${String(v % 60).padStart(2, "0")}`;
}

function useSecondsLeft(a: Approval): number {
  const { status, asked_at, wait_seconds } = a;
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (status !== "pending") return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [status]);
  return wait_seconds - (now - asked_at) / 1000;
}

const DONE: Record<string, { icon: typeof Check; text: string }> = {
  approved: { icon: Check, text: "Autorisé" },
  denied: { icon: X, text: "Refusé\u00a0: rien n'a été envoyé" },
  expired: { icon: Clock, text: "Pas de réponse à temps\u00a0: rien n'a été envoyé" },
};

function ApprovalCard({ a, ws }: { a: Approval; ws: number }) {
  const left = useSecondsLeft(a);
  const label = `${a.server} · ${a.title || a.tool}`;
  const args = JSON.stringify(a.args, null, 2);

  const decide = async (approve: boolean) => {
    setApproval(a.id, "sending");
    try {
      const r = await decideCall(ws, a.id, approve);
      setApproval(a.id, r.status as Approval["status"]);
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) {
        toast("Cette demande est déjà terminée");
        setApproval(a.id, "expired");
      } else {
        toast.error((e as Error).message || "Votre réponse n'a pas pu être envoyée");
        setApproval(a.id, "pending");
      }
    }
  };

  if (a.status in DONE) {
    const d = DONE[a.status];
    return (
      <div className="appr done" role="status">
        <Ic icon={d.icon} className="t3" />
        <span>
          {d.text} · <span className="mono">{label}</span>
        </span>
      </div>
    );
  }
  const busy = a.status === "sending";
  return (
    <div className="appr" role="group" aria-label={`Autoriser ${label}`}>
      <div className="row" style={{ gap: 8 }}>
        <Ic icon={a.reason === "document_content" ? ShieldAlert : Plug} className={a.reason === "document_content" ? "warn-text" : "t2"} />
        <span className="grow">
          Utiliser <b>{a.title || a.tool}</b> sur {a.server}&nbsp;?
        </span>
        <span className="cap" aria-label={`Il reste ${clock(left)}`}>{clock(left)}</span>
      </div>
      <p className="sm t2" style={{ margin: "6px 0 8px" }}>
        {a.why} L'assistant enverra ceci au serveur <b>{a.server}</b>&nbsp;:
      </p>
      <pre className="aargs" aria-label="Données envoyées">{args.length > ARGS_SHOWN ? args.slice(0, ARGS_SHOWN) + "\n…" : args}</pre>
      <div className="row flex-wrap" style={{ marginTop: 10, gap: 8 }}>
        <span className="grow cap">L'assistant pourra se servir de sa réponse.</span>
        <button className="btn ghost" disabled={busy} onClick={() => decide(false)}>Refuser</button>
        <button className="btn pri" disabled={busy} onClick={() => decide(true)}>{busy ? "Envoi…" : "Autoriser une fois"}</button>
      </div>
    </div>
  );
}

export function Approvals({ msg }: { msg: V2Message }) {
  const ws = useThread((s) => s.ws);
  if (!msg.approvals?.length || !ws) return null;
  return (
    <div className="apprs" aria-live="polite">
      {msg.approvals.map((a) => <ApprovalCard key={a.id} a={a} ws={ws} />)}
    </div>
  );
}
