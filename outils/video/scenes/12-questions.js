// Questions enregistrées : en écrire une, la retrouver, la reprendre dans une conversation. Une seule question posée.
const { api, preparer, menu, demander, lire, zone, reponses } = require('./commun-b');
const TITRE = 'Dépistage rénal', QUESTION = 'Quels examens permettent de dépister la maladie rénale chronique ?';

async function run(s, opts) {
  const ws = await preparer(s, opts, { documents: true }), p = s.page;
  // Relancée seule, la scène réécrit la même question.
  for (const q of (await api(s, 'GET', `/rag/chat/${ws}/prompts`)).saved)
    if (q.text === QUESTION) await api(s, 'DELETE', `/rag/chat/${ws}/prompts/${q.id}`);
  await p.goto(`${opts.base}/w/${ws}`, { waitUntil: 'load' });
  await s.sleep(800);

  s.mark('page', 'La page Questions garde celles qui servent souvent. Leur auteur est le seul à les voir.');
  await menu(s, 'Questions');
  const creer = p.getByRole('button', { name: 'Nouvelle question' });
  await creer.waitFor({ state: 'visible' });
  await s.sleep(1800);
  s.mark('creer', 'On écrit la question une fois, avec un nom court.');
  await s.click(creer);
  const boite = p.getByRole('dialog', { name: 'Nouvelle question' });
  await s.type(boite.getByRole('textbox', { name: 'Question', exact: true }), QUESTION, 25);
  await s.type(boite.getByRole('textbox', { name: /^Nom/ }), TITRE);
  await s.focus(boite, 'nouvelle-question');
  await s.sleep(1600);
  await s.click(boite.getByRole('button', { name: 'Enregistrer', exact: true }));
  const ligne = p.getByRole('list', { name: 'Questions enregistrées' }).getByRole('listitem').filter({ hasText: TITRE });
  await ligne.waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(ligne, 'question-enregistree');
  await s.sleep(1800);

  s.mark('reprendre', 'Un clic la remet dans la zone de question. On peut encore la modifier.');
  await s.click(ligne.getByRole('button', { name: new RegExp(TITRE) }).first());
  await zone(s).waitFor({ state: 'visible' });
  await s.focus('.composer', 'question-reprise');
  await s.sleep(2000);
  s.mark('rapide', 'Ici, le mode Rapide : une seule recherche, sans relecture.');
  await s.click(p.getByRole('button', { name: 'Mode de réponse' }));
  await s.focus(p.getByRole('menu'), 'modes');
  await s.sleep(1500);
  await s.click(p.getByRole('menuitem', { name: /^Rapide/ }));
  await demander(s, 'attente-question');
  s.mark('reponse', 'La réponse arrive dans une nouvelle conversation.');
  await lire(s, 'reponse');
  s.mark('marque-page', 'Le marque-page à côté de la question montre que celle-ci est enregistrée.');
  const marque = p.locator('.mu').last().getByRole('button', { name: /questions? enregistrées|Enregistrer la question/ });
  await s.move(marque);
  await s.focus(marque, 'marque-page');
  await s.sleep(1800);
  s.mark('compteur', 'La page Questions compte les utilisations.');
  await menu(s, 'Questions');
  await ligne.waitFor({ state: 'visible' });
  await s.focus(ligne, 'utilisee');
  await s.sleep(2200);
}
module.exports = { name: '12-questions', needs: ['01', '02'], run, QUESTION };
