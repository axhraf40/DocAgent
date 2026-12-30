// Les outils connectés dans une conversation : PubMed, ClinicalTrials.gov, puis openFDA avec demande d'accord. Trois questions.
// Refaire une seule partie : --set partie=pubmed (ou essais, openfda), avec un autre dossier --out pour garder la première prise.
const { api, preparer, menu, nouvelleConversation, choisirCompetence, taper, demander, lire, etapes, zone, option, jusqua, reponses } = require('./commun-b');
const { OUTILS } = require('./10-connecteurs');

/** Ouvre les étapes et le détail du premier appel. Rend faux si l'assistant n'a appelé aucun outil. */
async function detailsAppel(s, nom, texte) {
  const appel = reponses(s).last().locator('.tcall').first();
  if (!(await appel.count())) {
    s.note(`${nom}-sans-appel`, "l'assistant n'a appelé aucun outil : partie à refaire");
    console.warn(`  ${nom} : aucun appel d'outil dans cette réponse, à refaire avec --set partie=${nom}`);
    return false;
  }
  s.mark(`${nom}-details`, texte);
  await etapes(s, `${nom}-etapes`);
  await s.click(appel.getByRole('button', { name: 'Détails' }));
  const detail = appel.getByRole('region');
  await detail.waitFor({ state: 'visible' });
  await detail.evaluate((e) => e.scrollIntoView({ block: 'nearest' }));
  await s.sleep(400);
  await s.focus(detail, `${nom}-appel`);
  await s.sleep(3000);
  return true;
}

async function avecCompetence(s, nom, competence, debut, question, texte) {
  await nouvelleConversation(s);
  await zone(s).waitFor({ state: 'visible' });
  s.mark(nom, texte);
  await choisirCompetence(s, competence, debut);
  await taper(s, question);
  await s.focus('.composer', `${nom}-question`);
  await s.sleep(1500);
  await demander(s, `${nom}-attente`);
}

const PARTIES = {
  async pubmed(s) {
    await avecCompetence(s, 'pubmed', 'articles-recents', 'articles', 'metformine et insuffisance rénale', 'La compétence articles-recents demande une recherche dans PubMed.');
    s.mark('pubmed-reponse', "La réponse de l'assistant. Chaque article cité est à vérifier par son lien.");
    await lire(s, 'pubmed-reponse');
    await detailsAppel(s, 'pubmed', "Le détail de l'appel : les mots envoyés au serveur et le texte reçu.");
  },
  async essais(s) {
    await avecCompetence(s, 'essais', 'essais-cliniques', 'essais', "inhibiteurs SGLT2 dans la maladie rénale chronique", 'La compétence essais-cliniques demande une recherche dans ClinicalTrials.gov.');
    s.mark('essais-reponse', "La réponse de l'assistant sur les essais cliniques.");
    await lire(s, 'essais-reponse');
    await detailsAppel(s, 'essais', "Là aussi, l'appel reste visible dans les étapes.");
  },
  async openfda(s) {
    await nouvelleConversation(s);
    await zone(s).waitFor({ state: 'visible' });
    s.mark('openfda', 'Troisième service : les données de la FDA, sans compétence cette fois.');
    await s.type(zone(s), 'Que disent les données openFDA de la FDA sur la metformine ?');
    await s.focus('.composer', 'openfda-question');
    await s.sleep(1500);
    await demander(s, 'openfda-attente', async (reponse) => {
      const accord = s.page.getByRole('group', { name: /^Autoriser openfda/ });
      await s.wait('openfda-choix', (ms) => jusqua(s, async () => (await accord.isVisible()) || (await reponses(s).last().getAttribute('aria-busy')) === 'false', "l'outil n'est pas choisi", ms));
      if (!(await accord.isVisible())) return;
      s.mark('accord', "L'assistant demande l'accord avant l'envoi, et montre ce qui partirait.");
      await s.focus(accord, 'demande-d-accord');
      await s.sleep(3500);
      s.mark('autoriser', "Rien ne part avant « Autoriser une fois ». Sans réponse, l'appel est annulé.");
      await s.click(accord.getByRole('button', { name: 'Autoriser une fois' }));
      await s.sleep(800);
    });
    s.mark('openfda-reponse', "La réponse de l'assistant après l'appel.");
    await lire(s, 'openfda-reponse');
    await detailsAppel(s, 'openfda', "Le détail de l'appel garde la trace de l'accord donné.");
  },
};

async function run(s, opts) {
  const ws = await preparer(s, opts, { documents: true }), p = s.page;
  const serveurs = (await api(s, 'GET', `/workspaces/${ws}/mcp/servers`)).servers;
  for (const [nom, outil] of Object.entries(OUTILS)) {
    const x = serveurs.find((x) => x.name === nom), regle = x && x.enabled && x.tools.find((t) => t.name === outil);
    if (!regle || regle.policy !== (nom === 'openfda' ? 'ask' : 'auto')) throw new Error(`Outil ${outil} absent ou mal réglé : lancez d'abord la scène 10.`);
  }
  const voulues = option(opts, 'partie') ? [option(opts, 'partie')] : Object.keys(PARTIES);
  await p.goto(`${opts.base}/w/${ws}`, { waitUntil: 'load' });
  await zone(s).waitFor({ state: 'visible' });
  await s.sleep(800);
  for (const nom of voulues) await PARTIES[nom](s);

  s.mark('journal', "Le journal garde chaque appel : l'heure, l'outil, le résultat et la durée.");
  await menu(s, 'Outils connectés');
  await s.click(p.getByRole('button', { name: 'Derniers appels' }));
  const table = p.getByRole('table').last();
  await table.waitFor({ state: 'visible', timeout: 20000 });
  await table.evaluate((e) => e.scrollIntoView({ block: 'center' }));
  await s.sleep(500);
  await s.focus(table, 'journal');
  await s.sleep(3000);
}
module.exports = { name: '11-connecteurs-en-conversation', needs: ['01', '02', '08', '10'], run };
