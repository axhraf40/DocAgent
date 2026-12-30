// Les compétences dans une conversation : celle du catalogue, puis celle écrite dans la scène 08. Deux questions.
const { api, preparer, choisirCompetence, choisirDocument, taper, demander, lire, etapes, zone } = require('./commun-b');
const { PERSO } = require('./08-competences');

/** Remet les deux compétences si la scène 08 n'a pas tourné. */
async function verifier(s, ws) {
  const la = (await api(s, 'GET', `/workspaces/${ws}/skills`)).skills.filter((k) => k.enabled).map((k) => k.name);
  if (la.includes(PERSO.name) && la.includes('fiche-de-synthese')) return;
  throw new Error('Compétences absentes : lancez d’abord la scène 08.');
}

async function run(s, opts) {
  const ws = await preparer(s, opts, { documents: true }), p = s.page;
  await verifier(s, ws);
  await p.goto(`${opts.base}/w/${ws}`, { waitUntil: 'load' });
  await zone(s).waitFor({ state: 'visible' });
  await s.sleep(800);

  s.mark('document', 'Pour cette conversation, la recherche se fait dans un seul document.');
  if (!(await choisirDocument(s, /r[ée]nale/i))) s.note('document', 'aucun titre ne correspond : tous les documents');
  s.mark('barre', 'Taper « / » affiche les compétences utilisables.');
  await choisirCompetence(s, 'fiche-de-synthese', 'fiche');
  await s.sleep(900);
  s.mark('question-fiche', 'La compétence choisie apparaît sous la question.');
  await taper(s, 'la maladie rénale chronique : repérage et suivi');
  await s.focus('.composer', 'question-fiche');
  await s.sleep(1500);
  await demander(s, 'attente-fiche');
  s.mark('fiche', "La réponse indique en haut la compétence suivie.");
  await lire(s, 'reponse-fiche');
  s.mark('etapes', 'Les étapes montrent que la compétence a été suivie.');
  await etapes(s, 'etapes-fiche');
  await s.sleep(2200);

  s.mark('ma-competence', "Dans la même conversation, la compétence écrite à l'écran juste avant : /trois-points.");
  await choisirCompetence(s, PERSO.name, 'trois');
  await taper(s, 'comment ralentir son évolution ?');
  await s.focus('.composer', 'question-trois-points');
  await s.sleep(1500);
  await demander(s, 'attente-trois-points');
  s.mark('trois-points', 'La même conversation, avec une autre façon de répondre.');
  await lire(s, 'reponse-trois-points');
}
module.exports = { name: '09-competence-en-conversation', needs: ['01', '02', '08'], run };
