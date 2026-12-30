/**
 * What the agent is doing (08 §13).
 *
 * C2: the details of one tool call (parameters, summary, result as plain
 * text, sources, time, approval), folded behind a "Details" button.
 * C1: the activity tree of a Deep Research answer: the coordinator's plan,
 * then one row per worker with its status, current step, model, time,
 * tokens and sources; opening a worker lists its tool calls.
 * C3: Stop and Retry on workers, "Run in background", and the question the
 * run asks when some sub-questions found nothing.
 */
import { useEffect, useId, useState } from "react";
import {
  BarChart3,
  Check,
  ChevronDown,
  ChevronRight,
  Circle,
  CircleSlash,
  FileText,
  Globe,
  Loader2,
  RotateCcw,
  Square,
  Workflow,
  XCircle,
} from "lucide-react";
import type { ResearchTask, ToolCall } from "@/types";
import { runControl, useStream } from "./stream";
import { count, duration } from "./text";
import { ToolImages, ToolLinks } from "./ToolImages";
import { Ic } from "./ui";
import { fmtTokens, shortModel } from "./usage";
import type { V2Message } from "./types";

const APPROVAL: Record<NonNullable<ToolCall["approval"]>, string> = {
  auto: "Lancé sans demander (autorisé par votre réglage)",
  approved: "Autorisé par vous",
  declined: "Refusé par vous",
  expired: "Non lancé : pas de réponse à temps",
  blocked: "Bloqué par votre réglage",
};

/** A parameter value as text: strings as they are, anything else as JSON. */
export function argText(v: unknown): string {
  if (typeof v === "string") return v;
  try {
    return JSON.stringify(v) ?? String(v);
  } catch {
    return String(v);
  }
}

/** Names of the built-in tools in the user's words; other tools keep their label. */
const TOOL_WORDS: Record<string, string> = {
  search_documents: "Recherche dans les documents",
  list_documents: "Liste des documents",
  read_document: "Lecture d'un document",
  calculate: "Calcul",
  use_skill: "Compétence suivie",
  grep: "Recherche dans les fichiers",
  glob: "Fichiers trouvés",
  read_file: "Lecture d'un fichier",
  web_search: "Recherche sur le web",
  web_fetch: "Lecture d'une page web",
  code_execution: "Code exécuté",
};

/** What a call is called on its row: a label the server gave, else the tool in words. */
export function callLabel(c: ToolCall): string {
  if (c.label && c.label !== c.name) return c.label;
  return TOOL_WORDS[c.name] ?? (c.label || c.name || "Outil");
}

/** « 3 questions terminées sur 4 · 1 arrêtée » : une question sans résultat n'est pas terminée. */
export function researchProgress(tasks: ResearchTask[]): string {
  const n = tasks.length;
  const sum = (s: ResearchTask["status"]) => tasks.filter((t) => t.status === s).length;
  const parts = [`${count(sum("done"), "question terminée", "questions terminées")} sur ${n}`];
  if (sum("failed")) parts.push(count(sum("failed"), "en échec", "en échec"));
  if (sum("stopped")) parts.push(count(sum("stopped"), "arrêtée"));
  return parts.join(" · ");
}

/** Why a worker ended without findings, unless its status already says it. */
export function endReason(t: ResearchTask): string {
  if (!ended(t) || !t.error) return "";
  if (t.status === "stopped" && /^arrêtée? par vous\.?$/i.test(t.error.trim())) return "";
  return t.error;
}

/** The summary line of a call, in the user's words. */
export function callSummary(c: ToolCall): string {
  const s = (c.summary || "").trim();
  if (c.ok) return s || "Terminé";
  return s ? `Échec : ${s}` : "Échec";
}

/** One tool call: its summary, and its details behind a button (08 §13 C2). */
export function CallDetails({ call }: { call: ToolCall }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const args = Object.entries(call.args ?? {});
  const facts: string[] = [call.label || call.name];
  if (call.ms > 0) facts.push(duration(call.ms));
  if (call.approval) facts.push(APPROVAL[call.approval] ?? call.approval);
  return (
    <div className="tcall">
      <div className="tsum">
        <span className={call.ok ? "" : "bad"}>{callSummary(call)}</span>
        <button
          type="button"
          className="tdet"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen(!open)}
        >
          Détails
          <Ic icon={open ? ChevronDown : ChevronRight} />
        </button>
      </div>
      {open && (
        <div id={id} className="tbody" role="region" aria-label={`Détails : ${call.label || call.name}`}>
          {args.length ? (
            <dl className="targs">
              {args.map(([k, v]) => (
                <div key={k}>
                  <dt>{k}</dt>
                  <dd className="mono">{argText(v)}</dd>
                </div>
              ))}
            </dl>
          ) : (
            <p className="t3">Aucun paramètre</p>
          )}
          {/* plain text only: results come from documents and outside tools */}
          {call.result ? <pre className="tres mono">{call.result}</pre> : <p className="t3">Aucun texte en résultat</p>}
          {call.images?.length ? <ToolImages call={call} /> : call.links?.length ? <div className="tlinks"><ToolLinks links={call.links} /></div> : null}
          {call.sources?.length > 0 && (
            <p className="tsrc">
              Sources : <span className="mono">{call.sources.join(", ")}</span>
            </p>
          )}
          <p className="tfacts t3">{facts.join(" · ")}</p>
        </div>
      )}
    </div>
  );
}

const KIND = {
  documents: { icon: FileText, word: "Documents" },
  web: { icon: Globe, word: "Web" },
  data: { icon: BarChart3, word: "Données" },
} as const;

const STATUS: Record<ResearchTask["status"], string> = {
  pending: "En attente",
  running: "En cours",
  done: "Terminée",
  failed: "Échec",
  stopped: "Arrêtée",
};

const busy = (t: ResearchTask) => t.status === "running" || t.status === "pending";
const ended = (t: ResearchTask) => t.status === "failed" || t.status === "stopped";
/** the server allows two more runs of a sub-question (backend MAX_RETRIES) */
export const MAX_ATTEMPTS = 3;

/**
 * Whether a worker can run again now: it failed or was stopped, has runs
 * left, and the report is not being written yet (another worker still runs,
 * or the run is asking what to do).
 */
export function canRetry(t: ResearchTask, all: ResearchTask[], reviewing: boolean): boolean {
  if (!ended(t) || (t.attempts ?? 1) >= MAX_ATTEMPTS) return false;
  return reviewing || all.some(busy); // t itself has ended, so it is never one of them
}

/** The facts of a worker after its status, in reading order. */
export function workerFacts(t: ResearchTask, now: number): string[] {
  const out: string[] = [];
  const word = KIND[t.kind]?.word ?? t.kind;
  if (word) out.push(word);
  if (t.model) out.push(shortModel(t.model));
  const time = t.status === "running" && typeof t.started_at === "number" ? Math.max(0, now - t.started_at) : t.ms;
  if (time > 0) out.push(duration(time));
  const tin = t.input_tokens ?? 0;
  const tout = t.output_tokens ?? 0;
  if (tin + tout > 0) out.push(`${fmtTokens(tin)} jetons lus · ${fmtTokens(tout)} écrits`);
  if (t.source_count) out.push(count(t.source_count, "source"));
  if ((t.attempts ?? 1) > 1) out.push(`essai ${t.attempts}`);
  return out;
}

/** The key of the live turn showing this answer, if it is live. */
function useLiveKey(msg: V2Message): string | null {
  return useStream((s) => {
    for (const [key, l] of Object.entries(s.live)) if (l.answer.key === msg.key) return key;
    return null;
  });
}

/** The run can be steered: the answer is live and its research run still going. */
function steerable(msg: V2Message): boolean {
  return !!msg.streaming && !!msg.run && !msg.run.finished;
}

function StatusIcon({ t }: { t: ResearchTask }) {
  switch (t.status) {
    case "running":
      return <Ic icon={Loader2} className="spin t3" />;
    case "pending":
      return <Ic icon={Circle} className="t3" />;
    case "failed":
      return <Ic icon={XCircle} className="bad" />;
    case "stopped":
      return <Ic icon={CircleSlash} className="t3" />;
    default:
      return <Ic icon={Check} className="t3" />;
  }
}

function Worker({
  t,
  all,
  now,
  liveKey,
  reviewing,
}: {
  t: ResearchTask;
  all: ResearchTask[];
  now: number;
  liveKey: string | null;
  reviewing: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [sending, setSending] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const id = useId();
  const steps = t.steps ?? [];
  const K = KIND[t.kind]?.icon ?? FileText;
  const act = async (f: () => Promise<string | null>) => {
    setSending(true);
    setErr(null);
    const why = await f();
    setSending(false);
    setErr(why);
  };
  // Stop/Retry fade out by themselves when the worker's state moves on
  useEffect(() => setErr(null), [t.status]);
  const status = STATUS[t.status] ?? t.status;
  const doing = t.status === "running" && t.detail ? t.detail.replace(/\.\.\.$|…$/, "") : "";
  const why = endReason(t);
  return (
    <li className={"worker " + t.status}>
      <div className="whead">
        <button
          type="button"
          className="wtoggle"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen(!open)}
        >
          <StatusIcon t={t} />
          <Ic icon={K} className="t3 wkind" />
          <span className="wq">{t.question}</span>
          <Ic icon={open ? ChevronDown : ChevronRight} className="t3" />
        </button>
        {liveKey && busy(t) && (
          <button
            type="button"
            className="btn cp ghost"
            disabled={sending}
            aria-label={`Arrêter : ${t.question}`}
            onClick={() => act(() => runControl.stopTask(liveKey, t.id))}
          >
            <Ic icon={Square} />
            Arrêter
          </button>
        )}
        {liveKey && canRetry(t, all, reviewing) && (
          <button
            type="button"
            className="btn cp ghost"
            disabled={sending}
            aria-label={`Réessayer : ${t.question}`}
            onClick={() => act(() => runControl.retryTask(liveKey, t.id))}
          >
            <Ic icon={RotateCcw} />
            Réessayer
          </button>
        )}
      </div>
      <p className="wmeta">
        <span className={"wstatus " + t.status}>{status}</span>
        {doing && <span> · {doing}</span>}
        {why && <span> · {why}</span>}
        {workerFacts(t, now).map((f, i) => (
          <span key={i} className="t3">
            {" "}
            · {f}
          </span>
        ))}
      </p>
      {err && (
        <p className="werr" role="alert">
          {err}
        </p>
      )}
      {open && (
        <div id={id} className="wbody">
          {t.rationale && <p className="t3 wwhy">{t.rationale}</p>}
          {steps.length ? (
            <ol className="wsteps" aria-label={`Étapes : ${t.question}`}>
              {steps.map((c) => (
                <li key={c.id}>
                  <span className="wslabel">{callLabel(c)}</span>
                  <CallDetails call={c} />
                </li>
              ))}
            </ol>
          ) : (
            <p className="t3">{busy(t) ? "Aucune étape pour le moment" : "Aucune étape"}</p>
          )}
        </div>
      )}
    </li>
  );
}

/** The research part of the timeline: plan, then one row per worker (08 §13 C1). */
export function Activity({ msg, now }: { msg: V2Message; now: number }) {
  const liveKey = useLiveKey(msg);
  const r = msg.research;
  if (!r?.tasks?.length) return null;
  const key = steerable(msg) ? liveKey : null;
  const facts: string[] = [];
  if (r.orchestrator_model) facts.push(shortModel(r.orchestrator_model));
  if (typeof r.plan_ms === "number" && r.plan_ms > 0) facts.push(duration(r.plan_ms));
  const n = r.tasks.length;
  return (
    <li className="tstep activity">
      <div className="thead">
        <Ic icon={Workflow} className="t3" />
        <span className="tlabel">
          {count(n, "question prévue", "questions prévues")}
          {facts.length > 0 && <span className="t3"> · {facts.join(" · ")}</span>}
        </span>
      </div>
      <ul className="workers" aria-label="Questions de la recherche">
        {r.tasks.map((t) => (
          <Worker key={t.id} t={t} all={r.tasks} now={now} liveKey={key} reviewing={!!msg.review} />
        ))}
      </ul>
    </li>
  );
}

/** « Continuer en arrière-plan », next to the status of a live research run (08 §13 C3). */
export function BackgroundToggle({ msg }: { msg: V2Message }) {
  const liveKey = useLiveKey(msg);
  const [sending, setSending] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  if (!liveKey || !steerable(msg) || msg.review) return null;
  const on = !!msg.run?.background;
  return (
    <>
      <button
        type="button"
        className={"btn cp ghost bgtoggle" + (on ? " on" : "")}
        aria-pressed={on}
        disabled={sending}
        title={on ? "La recherche continue si vous fermez cette page ; une notification vous prévient à la fin" : undefined}
        onClick={async () => {
          setSending(true);
          setErr(await runControl.background(liveKey, !on));
          setSending(false);
        }}
      >
        {on && <Ic icon={Check} />}
        Continuer en arrière-plan
      </button>
      {on && <span className="t3 bgnote">Une notification vous préviendra à la fin</span>}
      {err && (
        <span className="werr" role="alert">
          {err}
        </span>
      )}
    </>
  );
}

/** Re-renders every second while `on`. */
function useTick(on: boolean) {
  const [, set] = useState(0);
  useEffect(() => {
    if (!on) return;
    const t = setInterval(() => set((x) => x + 1), 1000);
    return () => clearInterval(t);
  }, [on]);
}

/** Seconds left of a review that arrived at `askedAt` and waits `wait` seconds. */
export function secondsLeft(askedAt: number, wait: number, at = Date.now()): number {
  return Math.max(0, Math.ceil(wait - (at - askedAt) / 1000));
}

/**
 * Some sub-questions found nothing: retry them, or write the report without
 * them. The run writes the report by itself when the time runs out.
 */
export function ReviewPrompt({ msg }: { msg: V2Message }) {
  const liveKey = useLiveKey(msg);
  const [sending, setSending] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const review = msg.review;
  useTick(!!review);
  if (!review || !liveKey || !steerable(msg)) return null;
  const tasks = msg.research?.tasks ?? [];
  const failed = tasks.filter((t) => review.tasks.includes(t.id));
  const retryable = failed.filter((t) => canRetry(t, tasks, true));
  const n = failed.length || review.tasks.length;
  const left = secondsLeft(review.asked_at, review.wait_seconds);
  const go = async (f: () => Promise<string | null>) => {
    setSending(true);
    setErr(null);
    const why = await f();
    setSending(false);
    setErr(why);
  };
  const retryAll = async () => {
    for (const t of retryable) {
      const why = await runControl.retryTask(liveKey, t.id);
      if (why) return why;
    }
    return null;
  };
  return (
    <div className="rreview" role="group" aria-labelledby={`${msg.key}-rv`}>
      <p id={`${msg.key}-rv`}>
        {count(n, "question n'a rien donné.", "questions n'ont rien donné.")}{" "}
        {retryable.length ? "Réessayez, ou rédigez le rapport sans " : "Le rapport peut être rédigé sans "}
        {n === 1 ? "elle." : "elles."}
      </p>
      {failed.length > 0 && (
        <ul className="t3">
          {failed.map((t) => (
            <li key={t.id}>
              {t.question}
              {endReason(t) ? ` (${endReason(t)})` : ""}
            </li>
          ))}
        </ul>
      )}
      <div className="ract">
        {retryable.length > 0 && (
          <button type="button" className="btn cp pri" disabled={sending} onClick={() => go(retryAll)}>
            <Ic icon={RotateCcw} />
            {retryable.length === 1 ? "Réessayer" : `Réessayer les ${retryable.length}`}
          </button>
        )}
        <button type="button" className="btn cp sec" disabled={sending} onClick={() => go(() => runControl.proceed(liveKey))}>
          Rédiger le rapport
        </button>
        <span className="t3" aria-live="off">
          Rédaction dans {left} s
        </span>
      </div>
      {err && (
        <p className="werr" role="alert">
          {err}
        </p>
      )}
    </div>
  );
}
