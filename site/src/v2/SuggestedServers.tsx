/**
 * Serveurs à essayer : un clic remplit le nom et l'adresse, rien de plus.
 * La connexion reste à confirmer, et les outils sont coupés au départ.
 */
export type Suggested = { name: string; url: string; what: string; host: string };

const INDEPENDENT = "Hébergé par un développeur indépendant, sans clé. Ce n'est pas un service officiel.";

export const SUGGESTED: Suggested[] = [
  { name: "pubmed", url: "https://pubmed.caseyjhand.com/mcp", what: "Cherche des articles scientifiques dans PubMed.", host: INDEPENDENT },
  { name: "essais", url: "https://clinicaltrials.caseyjhand.com/mcp", what: "Cherche des essais cliniques dans ClinicalTrials.gov.", host: INDEPENDENT },
  { name: "openfda", url: "https://openfda.caseyjhand.com/mcp", what: "Consulte les données publiques de la FDA, l'agence américaine du médicament.", host: INDEPENDENT },
];

export function SuggestedServers({ picked, onPick }: { picked?: string; onPick: (s: Suggested) => void }) {
  return (
    <section aria-label="Serveurs à essayer" style={{ marginTop: 20 }}>
      <div className="flab">Serveurs à essayer</div>
      <p className="cap">
        Un clic remplit le nom et l'adresse, sans rien connecter. Si vous activez un outil, votre question ou des mots
        tirés d'elle sont envoyés à son serveur&nbsp;: n'y mettez aucun nom de patient.
      </p>
      <ul className="plist" style={{ marginTop: 8 }}>
        {SUGGESTED.map((s) => (
          <li key={s.name}>
            <button type="button" className="pmain" aria-label={`Choisir ${s.name}`} aria-pressed={picked === undefined ? undefined : picked === s.url}
              onClick={() => onPick(s)}>
              <span className="row" style={{ gap: 6, flexWrap: "wrap" }}>
                <span className="tt mono">{s.name}</span>
                {picked === s.url && <span className="badge ok">Choisi</span>}
              </span>
              <span className="t2">{s.what}</span>
              <span className="cap">{s.host}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
