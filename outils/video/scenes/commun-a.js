// Gestes communs aux scènes 01 à 07. Une scène peut être relancée seule : `preparer` rétablit d'abord le compte, l'espace et les documents.
const COMPTE = { nom: 'Démo', email: 'demo@docagent.test', motDePasse: process.env.DEMO_PASSWORD || 'demo-docagent-2026' }; // compte fictif, copie de test seulement
const ESPACE = 'Démonstration';

/** Appel au site depuis la page, avec sa session. Un formulaire (login, signup) est envoyé tel quel. */
async function appel(s, methode, chemin, corps, formulaire = false) {
  return s.page.evaluate(async ([methode, chemin, corps, formulaire]) => {
    const r = await fetch(formulaire ? chemin : '/api/v1' + chemin, {
      method: methode,
      headers: corps && !formulaire ? { 'content-type': 'application/json' } : undefined,
      body: !corps ? undefined : formulaire ? new URLSearchParams(corps) : JSON.stringify(corps),
    });
    const texte = await r.text();
    let json = null;
    try { json = JSON.parse(texte); } catch { /* page HTML ou réponse vide */ }
    return { status: r.status, ok: r.ok, json };
  }, [methode, chemin, corps, formulaire]);
}

async function lire(s, chemin) {
  const r = await appel(s, 'GET', chemin);
  if (!r.ok) throw new Error(`${chemin} : réponse ${r.status}`);
  return r.json;
}

/** Ouvre la session du compte de démonstration, sans rien montrer. Rend vrai si le compte existait déjà. */
async function connecter(s) {
  if ((await lire(s, '/auth/me')).email === COMPTE.email) return true;
  await appel(s, 'POST', '/login', { email: COMPTE.email, password: COMPTE.motDePasse, next: '/' }, true);
  if ((await lire(s, '/auth/me')).email === COMPTE.email) return true;
  await appel(s, 'POST', '/signup', { name: COMPTE.nom, email: COMPTE.email, password: COMPTE.motDePasse, next: '/' }, true);
  if ((await lire(s, '/auth/me')).email !== COMPTE.email) throw new Error('Le compte de démonstration ne peut pas être ouvert.');
  return false;
}

const documents = (s, ws) => lire(s, `/documents/workspace/${ws}`);
const espace = async (s) => (await lire(s, '/workspaces')).find((w) => w.name === ESPACE && w.role === 'owner');

/** Compte ouvert, choix par défaut, espace « Démonstration » avec les exemples de la HAS. Rend le numéro de l'espace. */
async function preparer(s) {
  await s.goto('/');
  await connecter(s);
  await s.page.evaluate(() => {
    for (const cle of ['docagent_mode', 'docagent_model', 'docagent_sidebar', 'docagent_pane']) localStorage.removeItem(cle);
    localStorage.setItem('theme', 'light');
  });
  let e = await espace(s);
  if (!e) {
    const r = await appel(s, 'POST', '/workspaces', { name: ESPACE });
    if (!r.ok) throw new Error(`L'espace n'a pas pu être créé (${r.status}).`);
    e = r.json;
  }
  if ((await documents(s, e.id)).filter((d) => d.example).length < 2) { // un seul : c'est peut-être le PDF déposé par la scène 02
    const r = await appel(s, 'POST', `/documents/corpus/${e.id}`);
    if (!r.ok) throw new Error(`Les exemples n'ont pas pu être ajoutés (${r.status}).`);
  }
  const fin = Date.now() + 300000;
  while (!(await documents(s, e.id)).filter((d) => d.example).every((d) => d.status === 'indexed')) {
    if (Date.now() > fin) throw new Error("Les exemples de la HAS ne sont pas prêts : attendez la fin de leur lecture.");
    await s.sleep(3000);
  }
  return e.id;
}

/** Document d'exemple reconnu par un morceau de son titre. */
async function trouver(s, ws, motif) {
  const d = (await documents(s, ws)).find((x) => motif.test(`${x.display_name} ${x.original_filename}`));
  if (!d) throw new Error(`Document introuvable : ${motif}`);
  return d;
}

const champ = (s) => s.page.getByRole('textbox', { name: 'Votre question' });
const reponses = (s) => s.page.getByRole('article', { name: 'Réponse', exact: true });
const derniere = (s) => reponses(s).last();

async function nouvelle(s, ws) {
  await s.goto(`/w/${ws}`);
  await champ(s).waitFor();
}

/** Attend la fin de la réponse numéro `rang` (à partir de 0). Une panne du modèle fait échouer la scène : elle est à relancer. */
async function finDeReponse(s, id, rang, delai) {
  const r = reponses(s).nth(rang);
  await s.wait(id, async (max) => {
    await r.waitFor({ timeout: 60000 });
    await s.page.waitForFunction(([n]) => {
      const a = document.querySelectorAll('article.ans')[n];
      return a && a.getAttribute('aria-busy') === 'false' && ![...document.querySelectorAll('.composer .cbar button')].some((b) => b.textContent.trim() === 'Arrêter');
    }, [rang], { timeout: delai || max, polling: 200 });
  });
  const panne = r.locator('.notice.err');
  if (await panne.count()) throw new Error('Réponse interrompue : ' + (await panne.first().innerText()).replace(/\s+/g, ' ').slice(0, 200));
  await s.sleep(600);
  return r;
}

/** Écrit la question, l'envoie, attend la réponse et la montre depuis son début. */
async function poser(s, id, question, { delai } = {}) {
  const rang = await reponses(s).count();
  await s.type(champ(s), question, 22);
  await s.sleep(700);
  await s.click(s.page.getByRole('button', { name: 'Envoyer', exact: true }));
  await s.page.getByRole('button', { name: 'Arrêter', exact: true }).first().waitFor({ timeout: 5000 }).catch(() => { /* réponse déjà finie */ });
  const r = await finDeReponse(s, id, rang, delai);
  await montrer(s, r);
  return r;
}

/** Fait défiler doucement la zone qui contient `cible` jusqu'à la placer à `marge` pixels du haut. */
async function montrer(s, cible, marge = 90) {
  await cible.evaluate((el, marge) => new Promise((fin) => {
    let z = el.parentElement;
    while (z && !(z.scrollHeight > z.clientHeight + 2 && /auto|scroll/.test(getComputedStyle(z).overflowY))) z = z.parentElement;
    if (!z) return fin();
    const de = z.scrollTop, but = Math.max(0, Math.min(z.scrollHeight - z.clientHeight, de + el.getBoundingClientRect().top - z.getBoundingClientRect().top - marge));
    const duree = Math.min(1200, 300 + Math.abs(but - de) * 0.6), t0 = performance.now();
    const pas = (t) => {
      const p = Math.min(1, (t - t0) / duree);
      z.scrollTop = de + (but - de) * (p < 0.5 ? 2 * p * p : 1 - (2 - 2 * p) ** 2 / 2);
      if (p < 1) requestAnimationFrame(pas); else fin();
    };
    requestAnimationFrame(pas);
  }), marge);
  await s.sleep(400);
}

/** Pastilles de source d'une réponse, et le volet qu'elles ouvrent. */
const sources = (r) => r.locator('button.chip[data-ref]');
const volet = (s) => s.page.getByRole('region', { name: 'Source', exact: true });
const page = (s, n) => volet(s).getByRole('group', { name: n ? new RegExp(`^Page ${n} de `) : /^Page \d+ de / });

/** Attend que l'image de la page ouverte dans le volet soit vraiment affichée. */
async function pageAffichee(s, n) {
  const image = page(s, n).first().locator('img');
  await image.waitFor({ timeout: 30000 });
  await image.evaluate((i) => i.decode());
  await s.sleep(500);
  return page(s, n).first();
}

const fermerVolet = (s) => s.click(s.page.getByRole('button', { name: 'Fermer le volet' }));

module.exports = { COMPTE, ESPACE, appel, lire, connecter, documents, espace, preparer, trouver, champ, reponses, derniere, nouvelle, finDeReponse, poser, montrer, sources, volet, page, pageAffichee, fermerVolet };
