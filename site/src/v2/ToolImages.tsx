/** Images et liens rendus par un outil connecté : sous la réponse et dans les détails de l'appel. */
import { useState } from "react";
import { Download, ExternalLink } from "lucide-react";
import type { ToolCall, ToolLink } from "@/types";
import { Ic } from "./ui";
import type { V2Message } from "./types";

/** Texte lu à la place de l'image : l'outil, puis la demande qui lui a été envoyée. */
export function imageAlt(call: ToolCall): string {
  const asked = [call.args?.prompt, call.args?.description, call.args?.text].find((v): v is string => typeof v === "string" && !!v.trim());
  const by = `Image créée par ${call.label || call.name}`;
  return asked ? `${by} : ${asked.trim().slice(0, 300)}` : by;
}


/** Le nom de domaine est toujours écrit : la personne sait où le lien mène avant de l'ouvrir. */
export function ToolLinks({ links }: { links?: ToolLink[] }) {
  return (links ?? []).filter((l) => l.url.startsWith("https://")).map((l) => (
    <a key={l.url} className="btn ghost cp" href={l.url} target="_blank" rel="noopener noreferrer">
      <Ic icon={ExternalLink} />
      Ouvrir <span className="host">{l.host}</span>
    </a>
  ));
}

function Picture({ src, alt, n }: { src: string; alt: string; n: string }) {
  const [gone, setGone] = useState(false);
  if (gone) return <p className="t3">Cette image n'est plus disponible.</p>;
  return (
    <>
      <img src={src} alt={alt} onError={() => setGone(true)} />
      <a className="btn sec cp" href={src} download aria-label={`Télécharger l'image${n}`}>
        <Ic icon={Download} />
        Télécharger{n}
      </a>
    </>
  );
}

export function ToolImages({ call }: { call: ToolCall }) {
  const images = call.images ?? [];
  if (!images.length) return null;
  return (
    <figure className="timg">
      {images.map((i, at) => <Picture key={i.url} src={i.url} alt={imageAlt(call)} n={images.length > 1 ? ` ${at + 1}` : ""} />)}
      <ToolLinks links={call.links} />
      <figcaption className="cap">Créé par {call.label || call.name}, absent de vos documents</figcaption>
    </figure>
  );
}

/** Toutes les images créées pour une réponse. */
export function AnswerImages({ msg }: { msg: V2Message }) {
  return msg.steps.map((s, i) => s.call?.images?.length ? <ToolImages key={s.call.id || i} call={s.call} /> : null);
}
