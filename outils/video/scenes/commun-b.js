// Gestes communs aux scènes 08 à 14 : session du compte Démo, espace de travail, questions et réponses.
// Le compte, l'espace et la reconnexion sont ceux des scènes 01 à 07.
const { ESPACE, connecter } = require('./commun-a');
const MINUTES_5 = 300000;

/** Option --set clé=valeur du lanceur. */
const option = (opts, key) => (opts && opts.set && opts.set[key]) || undefined;
const sansAccent = (t) => t.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

/** Appel au site avec la session de la page. Sert à préparer une scène, jamais à remplacer un geste montré. */
async function api(s, method, path, body) {
  const r = await s.page.evaluate(async ([method, path, body]) => {
    const r = await fetch('/api/v1' + path, { method, headers: body ? { 'content-type': 'application/json' } : {}, body: body && JSON.stringify(body) });
    const text = await r.text();
    return { status: r.status, data: text ? JSON.parse(text) : null };
  }, [method, path, body]);
  if (r.status >= 400) throw new Error(`${method} ${path} : ${r.status} ${JSON.stringify(r.data).slice(0, 200)}`);
  return r.data;
}

/** Attend qu'une condition lue dans la page soit vraie. */
async function jusqua(s, condition, quoi, ms = MINUTES_5) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const v = await condition();
    if (v) return v;
    await s.sleep(250);
  }
  throw new Error(`Attente trop longue : ${quoi}`);
}

/** Ouvre une adresse du site et attend le menu. */
async function ouvrir(s, base, chemin) {
  await s.page.goto(base + chemin, { waitUntil: 'load' });
  await s.page.getByRole('main').first().waitFor({ state: 'visible', timeout: 60000 });
  await s.sleep(700);
}

/** Session, espace « Démonstration », réglages d'affichage par défaut. Avant le premier repère : le montage laisse ces images de côté.
 *   Rend le numéro de l'espace. `documents` : il en faut au moins un de prêt. */
async function preparer(s, opts, { documents = false } = {}) {
  await ouvrir(s, opts.base, '/');
  await connecter(s);
  await s.page.evaluate(() => {
    for (const cle of ['docagent_mode', 'docagent_model', 'docagent_sidebar', 'docagent_pane']) localStorage.removeItem(cle);
    localStorage.setItem('theme', 'light');
  });
  const nom = option(opts, 'espace') || ESPACE;
  let ws = (await api(s, 'GET', '/workspaces')).find((w) => w.name === nom);
  if (!ws) ws = await api(s, 'POST', '/workspaces', { name: nom });
  if (documents) {
    const prets = async () => (await api(s, 'GET', `/documents/workspace/${ws.id}`)).filter((d) => d.status === 'indexed').length;
    if (!(await prets())) {
      await api(s, 'POST', `/documents/corpus/${ws.id}`);
      await jusqua(s, prets, "aucun document de l'espace n'est prêt");
    }
  }
  return ws.id;
}

/** Va sur une page par le menu de gauche. */
async function menu(s, nom) {
  await s.click(s.page.getByRole('complementary', { name: 'Navigation' }).getByRole('button', { name: nom }));
  await s.sleep(500);
}
const nouvelleConversation = (s) => menu(s, /^Nouvelle conversation/);

const zone = (s) => s.page.getByRole('textbox', { name: 'Votre question' });
/** Continue à taper là où est le curseur du texte. */
async function taper(s, texte, delai = 35) { await s.page.keyboard.type(texte, { delay: delai }); await s.sleep(300); }

/** Choisit une compétence en tapant « / » et le début de son nom, puis en cliquant sur la proposition. */
async function choisirCompetence(s, nom, debut) {
  await s.type(zone(s), '/', 60);
  const liste = s.page.getByRole('listbox', { name: 'Compétences' });
  await liste.waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(liste, 'liste-competences');
  await s.sleep(1600);
  await taper(s, debut, 60);
  await s.click(liste.getByRole('option').filter({ hasText: '/' + nom }));
  await s.page.keyboard.press('End');
  await s.focus(s.page.locator('.sktag'), 'competence-choisie');
}

const reponses = (s) => s.page.locator('article.ans');

/**
 * Envoie la question et attend la réponse entière. `pendant` tourne pendant l'attente (demande d'accord, étapes).
 * Une réponse en échec arrête la scène : elle ne doit pas entrer dans le film.
 */
async function demander(s, id, pendant) {
  const avant = await reponses(s).count();
  // Une notification s'affiche par-dessus le bouton Envoyer : on attend qu'elle parte, sinon on envoie avec Entrée.
  const avis = s.page.locator('[data-sonner-toast]');
  for (let i = 0; i < 40 && (await avis.count()); i++) await s.sleep(250);
  if (await avis.count()) await zone(s).press('Enter');
  else await s.click(s.page.getByRole('button', { name: 'Envoyer', exact: true }));
  await reponses(s).nth(avant).waitFor({ state: 'visible', timeout: 60000 });
  if (pendant) await pendant(reponses(s).nth(avant));
  await finir(s, id, avant);
  return reponses(s).last();
}
const finie = async (s, avant) => (await reponses(s).count()) > avant && (await reponses(s).last().getAttribute('aria-busy')) === 'false';
async function finir(s, id, avant) {
  await s.wait(id, (ms) => jusqua(s, () => finie(s, avant), 'la réponse ne se termine pas', ms));
  await s.sleep(900); // la copie enregistrée remplace la réponse en direct
  const echec = reponses(s).last().locator('.notice.err');
  if (await echec.count()) throw new Error('Réponse en échec : ' + (await echec.first().innerText()).slice(0, 250));
}

/** Remonte au début de la dernière réponse, puis la parcourt lentement jusqu'en bas. */
async function lire(s, id, pause = 2200) {
  const r = reponses(s).last(), fil = s.page.locator('.main .scroll').first();
  await r.evaluate((e) => e.scrollIntoView({ block: 'start' }));
  await s.sleep(400);
  await s.focus(r, id);
  await s.sleep(pause);
  for (let i = 0; i < 6; i++) {
    const reste = await fil.evaluate((e) => e.scrollHeight - e.scrollTop - e.clientHeight);
    if (reste < 40) break;
    await s.scroll(Math.min(reste, 480), fil);
    await s.sleep(1600);
  }
}

/** Ouvre les étapes de la dernière réponse et les laisse à l'écran. */
async function etapes(s, id) {
  const r = reponses(s).last(), b = r.locator('.status-wrap > button.status');
  await b.evaluate((e) => e.scrollIntoView({ block: 'center' }));
  await s.click(b);
  const liste = r.getByRole('list', { name: 'Étapes' });
  await liste.waitFor({ state: 'visible' });
  await s.sleep(500);
  await s.focus(liste, id);
  return liste;
}

/** Cherche dans un seul document, si un titre correspond ; sinon garde tous les documents. Rend le titre choisi. */
async function choisirDocument(s, motif) {
  await s.click(s.page.getByRole('button', { name: /^Documents où chercher/ }));
  const boite = s.page.getByRole('dialog', { name: 'Documents où chercher' });
  await boite.waitFor({ state: 'visible' });
  const ligne = boite.locator('.picklist label').filter({ hasText: motif }).first();
  const titre = (await ligne.count()) ? (await ligne.innerText()).trim() : null;
  if (titre) { await s.click(ligne); await s.focus(boite, 'document-choisi'); await s.sleep(1500); }
  await s.page.keyboard.press('Escape');
  await s.sleep(300);
  return titre;
}

/** Interrupteur (la case elle-même est cachée sous son dessin). */
const interrupteur = (cadre, nom) => cadre.locator('label.switch').filter({ has: cadre.page().getByRole('switch', { name: nom, exact: true }) });

/** Attend un message court du site. */
const message = (s, texte, ms = 20000) => s.page.locator('[data-sonner-toast]').filter({ hasText: texte }).first().waitFor({ state: 'visible', timeout: ms });

module.exports = { ESPACE, option, sansAccent, api, jusqua, ouvrir, preparer, menu, nouvelleConversation, zone, taper, choisirCompetence,
  reponses, demander, lire, etapes, choisirDocument, interrupteur, message };
