"""Évaluation sur le jeu de test : recherche seule, puis réponses des deux modes.

    python scripts/evaluer.py recherche --data COPIE --sortie resultats
    python scripts/evaluer.py reponses  --data COPIE --sortie resultats [--limite 2]

COPIE est une copie du dossier data, jamais celui du site ouvert (Qdrant embarqué n'accepte qu'un programme).
Les réponses sont ajoutées au fur et à mesure : relancer la commande reprend où elle s'est arrêtée.
Le script ne juge pas l'exactitude des réponses, il enregistre de quoi la juger.
"""
import argparse
import json
import os
import re
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from docagent.agent import CITATION, Agent  # noqa: E402
from docagent.config import Settings  # noqa: E402
from docagent.library import Library  # noqa: E402
from docagent.llm import LLMClient, reader  # noqa: E402
from docagent.store import Store  # noqa: E402

PAR_MINUTE = 12  # appels par minute et par modèle, sous la limite gratuite


class Rythme:
    """Espace les appels à un même modèle pour ne pas provoquer de refus."""

    def __init__(self, llm: LLMClient):
        self.verrou, self.prochain, self.appel = threading.Lock(), {}, llm._create
        llm._create = self

    def __call__(self, model, **request):
        with self.verrou:
            quand = max(time.monotonic(), self.prochain.get(model, 0))
            self.prochain[model] = quand + 60 / PAR_MINUTE
        time.sleep(max(0, quand - time.monotonic()))
        return self.appel(model, **request)


def questions(corpus: Path, data: Path) -> list[dict]:
    """Jeu de test, avec les identifiants de documents de cette base."""
    connus = {Path(e["info"]["name"]).stem: e["info"]["id"]
              for e in json.loads((data / "documents.json").read_text(encoding="utf-8"))}
    lignes = (corpus / "questions.jsonl").read_text(encoding="utf-8").splitlines()
    qs = [json.loads(ligne) for ligne in lignes if ligne]
    for page in (p for q in qs for p in q["pages_requises"] + q["pages_alternatives"]):
        page["doc_id"] = connus[page["doc_id"]]
    return qs


def attendues(q: dict) -> set[tuple[str, int]]:
    return {(p["doc_id"], p["page"]) for p in q["pages_requises"] + q["pages_alternatives"]}


def recherche(store: Store, qs: list[dict], sortie: Path) -> None:
    """Rang de la première bonne page, dans le texte seul puis avec les lectures du modèle de vision."""
    lignes = []
    for q in (q for q in qs if q["repondable"]):
        rangs = {}
        for nom, chercher in (("texte", store.search_text), ("lectures", store.search_pages)):
            pages = list(dict.fromkeys((h.doc_id, h.page) for h in chercher(q["question"], 60)))
            rangs[nom] = next((i for i, p in enumerate(pages, 1) if p in attendues(q)), None)
        lignes.append({"id": q["id"], "suffisant": q["texte_extrait_suffisant"], "type": q["type_element"], **rangs})
    (sortie / "recherche.json").write_text(json.dumps(lignes, ensure_ascii=False, indent=1), encoding="utf-8")
    for nom in ("texte", "lectures"):
        for groupe in ("oui", "partiel", "non", None):
            r = [x[nom] for x in lignes if groupe in (None, x["suffisant"])]
            if r:
                print(nom, groupe or "ensemble", len(r), *(sum(bool(v and v <= k) for v in r) for k in (1, 3, 6)),
                      "MRR", round(sum(1 / v for v in r if v and v <= 6) / len(r), 3))


def reponses(agent: Agent, qs: list[dict], sortie: Path, limite: int, fils: int) -> None:
    fichier, verrou, erreurs = sortie / "reponses.jsonl", threading.Lock(), [0]
    faites = set()
    if fichier.exists():
        faites = {(x["id"], x["mode"]) for x in map(json.loads, fichier.read_text(encoding="utf-8").splitlines())}
    travail = [(q, m) for q in qs for m in ("texte", "multimodal") if (q["id"], m) not in faites]
    travail = travail[:limite or None]

    def une(tache):
        q, mode = tache
        if erreurs[0] >= 5:  # limite du jour atteinte ou service en panne
            return
        texte, sources, etapes, fin, erreur = "", [], [], {}, ""
        for e in agent.run(q["question"], mode=mode):
            if e.type == "token":
                texte += e.data["text"]
            elif e.type == "revise":
                etapes.append({"type": "revise", "avant": texte})
                texte = ""
            elif e.type == "sources":
                sources = [{"n": s["n"], "doc_id": s["doc_id"], "page": s["page"]} for s in e.data["sources"]]
            elif e.type == "error":
                erreur = e.data["message"]
            elif e.type == "done":
                fin = e.data
            else:
                etapes.append({"type": e.type, **e.data})
        if erreur:
            erreurs[0] += 1
            print("ERREUR", q["id"], mode, erreur, flush=True)
            return
        erreurs[0] = 0
        citees = {int(n) for g in CITATION.findall(texte) for n in re.findall(r"\d+", g)}
        ligne = {"id": q["id"], "mode": mode, "reponse": texte, "sources": sources, "citees": sorted(citees),
                 "bonne_page_citee": bool(attendues(q) & {(s["doc_id"], s["page"]) for s in sources if s["n"] in citees}),
                 "bonne_page_trouvee": bool(attendues(q) & {(s["doc_id"], s["page"]) for s in sources}),
                 "secondes": fin.get("seconds"), "modeles": fin.get("models"), "etapes": etapes}
        with verrou, fichier.open("a", encoding="utf-8") as f:
            f.write(json.dumps(ligne, ensure_ascii=False) + "\n")
        print(q["id"], mode, ligne["secondes"], "s, bonne page citée :", ligne["bonne_page_citee"], flush=True)

    with ThreadPoolExecutor(fils) as pool:
        list(pool.map(une, travail))
    print("terminé" if erreurs[0] < 5 else "arrêté après 5 erreurs de suite")


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("etape", choices=["recherche", "reponses"])
    p.add_argument("--data", required=True, type=Path)
    p.add_argument("--sortie", required=True, type=Path)
    p.add_argument("--limite", type=int, default=0)
    p.add_argument("--fils", type=int, default=4)
    a = p.parse_args()
    a.sortie.mkdir(parents=True, exist_ok=True)
    os.environ["DATA_DIR"] = str(a.data)
    s = Settings()
    llm = LLMClient(s)
    Rythme(llm)
    store = Store(s, llm)
    qs = questions(s.corpus_dir, a.data)
    if a.etape == "recherche":
        recherche(store, qs, a.sortie)
    else:
        print("modèles :", llm.models)
        library = Library(s, reader(s, llm), store)
        reponses(Agent(s, llm, store, library.catalogue), qs, a.sortie, a.limite, a.fils)


if __name__ == "__main__":
    main()
