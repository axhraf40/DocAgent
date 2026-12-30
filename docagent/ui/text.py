"""Mise en forme des textes : renvois aux pages, étapes de l'agent, accords."""
from __future__ import annotations

import re

from ..schemas import AgentEvent, PageElement, Source

NBSP = "\u00a0"
_CITE = re.compile(r"\[\s*(S\s?\d+(?:\s*[,;]\s*S?\s?\d+)*)\s*\]")
_PARTIAL = re.compile(r"\[\s*(?:S[\dS,;\s]*)?$")
KIND_LABELS = {"tableau": "Tableau", "graphique": "Graphique", "schema": "Schéma", "image": "Image"}


def plural(n: int, word: str, many: str | None = None) -> str:
    return f"{n}{NBSP}{word if n < 2 else many or word + 's'}"


def escape_md(text: str) -> str:
    """Neutralise le Markdown d'un nom de document ou d'une question."""
    return re.sub(r"([\\`*_{}\[\]<>#|~$:])", r"\\\1", text)


def safe_url(url: str) -> str:
    """Une parenthèse dans l'adresse fermerait le lien Markdown."""
    return url.replace("(", "%28").replace(")", "%29")


def short_title(label: str) -> str:
    """Met le type du document en tête : dans une liste, c'est la fin d'un long titre qui serait coupée.

    « Parcours de soins du patient – guide (2025) » devient « Guide (2025), parcours de soins du patient ».
    """
    match = re.fullmatch(r"(.+) – ([^–]+?)( \(\d{4}[^)]*\))?", label)
    if not match:
        return label
    subject, kind, year = match.groups()
    return f"{kind[0].upper()}{kind[1:]}{year or ''}, {subject[0].lower()}{subject[1:]}"


def model_text(text: str) -> str:
    """Le Markdown du modèle est conservé, mais pas les formules ni les directives de Streamlit."""
    text = text.replace("$", r"\$")
    # Une image distante ferait sortir une requête du poste de l'utilisateur.
    text = re.sub(r"!\[([^\]]*)\]\([^)]*\)", r"\1", text)
    return re.sub(r":(?=[a-z_-]+(?:\[|/|:))", r"\:", text)


def cited_numbers(text: str) -> list[int]:
    found = [int(n) for group in _CITE.findall(text) for n in re.findall(r"\d+", group)]
    return list(dict.fromkeys(found))


def page_label(page: int) -> str:
    return f"p.{NBSP}{page}"


def link_citations(text: str, sources: list[Source], turn_id: int, streaming: bool = False) -> str:
    """Remplace [S1] par un renvoi cliquable à la page, comme « p. 14 »."""
    pages = {s.n: s.page for s in sources}

    def marker(match: re.Match) -> str:
        out = []
        for n in map(int, re.findall(r"\d+", match.group(1))):
            if n in pages:
                out.append(f"[{page_label(pages[n])}](#source-{turn_id}-{n})")
            else:
                out.append("(source introuvable)")
        return " ".join(out)

    text = model_text(text)
    if streaming:
        text = _PARTIAL.sub("", text)
    return _CITE.sub(marker, text)


def describe_step(event: AgentEvent) -> str:
    d = event.data
    if event.type == "plan":
        queries = d.get("queries") or []
        if not queries:
            return "Aucune recherche nécessaire"
        return "Recherches prévues : " + " ; ".join(escape_md(q) for q in queries)
    if event.type == "search":
        return f"Recherche « {escape_md(d.get('query', ''))} » : {plural(d.get('pages', 0), 'page trouvée', 'pages trouvées')}"
    if event.type == "review":
        kept = plural(d.get("kept", 0), "page retenue", "pages retenues")
        if d.get("enough", True):
            return f"Examen des images de pages : {kept}"
        missing = d.get("missing")
        return f"Examen des images de pages : {kept}" + (f", il manque {escape_md(missing)}" if missing else "")
    if event.type == "verify":
        if d.get("ok", True) is None:
            return "Réponse non vérifiée : aucun autre modèle disponible"
        if d.get("ok", True):
            return "Réponse comparée aux pages : conforme"
        return f"Réponse comparée aux pages : {escape_md(d.get('problem') or 'un point à corriger')}"
    return "Réponse réécrite après la vérification"


def current_action(steps: list[AgentEvent], has_text: bool) -> str:
    if not steps:
        return "Préparation des recherches"
    last = steps[-1].type
    if last == "plan":
        return "Recherche dans les documents"
    if last == "search":
        return "Lecture des pages trouvées"
    if last == "revise":
        return "Correction de la réponse"
    return "Rédaction et vérification de la réponse" if has_text else "Rédaction de la réponse"


def steps_summary(steps: list[AgentEvent]) -> str:
    parts = [plural(sum(s.type == "search" for s in steps), "recherche")]
    reviews = [s for s in steps if s.type == "review"]
    if reviews:
        parts.append(plural(reviews[-1].data.get("kept", 0), "page retenue", "pages retenues"))
    checks = [s for s in steps if s.type == "verify"]
    if checks:
        parts.append({None: "réponse non vérifiée", True: "réponse vérifiée"}.get(checks[-1].data.get("ok", True), "point à contrôler"))
    return ", ".join(parts)


def element_title(e: PageElement) -> str:
    return KIND_LABELS[e.kind] + (f" : {escape_md(e.title)}" if e.title else "")


def duration(seconds: float) -> str:
    if seconds < 60:
        return f"{seconds:.1f}".replace(".", ",") + f"{NBSP}s"
    return f"{int(seconds // 60)}{NBSP}min {int(seconds % 60):02d}{NBSP}s"
