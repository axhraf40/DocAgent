// Réglages, notifications, limite du jour, thème sombre, puis le site sur un téléphone. Aucune question posée.
// La vue de téléphone est une prise à part, dans le dossier 14-reglages-telephone : images verticales de 975 x 2110.
const { api, preparer, menu, ouvrir, jusqua, reponses } = require('./commun-b');
const { scene } = require('../lib');

async function telephone(s, opts, ws) {
  const p = s.page;
  await ouvrir(s, opts.base, `/w/${ws}`);
  s.mark('telephone', 'Le site s\'adapte à un écran de téléphone.');
  await s.sleep(2200);
  s.mark('telephone-menu', 'Le menu devient un tiroir.');
  await s.click(p.getByRole('button', { name: 'Ouvrir le menu' }));
  const tiroir = p.getByRole('complementary', { name: 'Navigation' });
  await tiroir.waitFor({ state: 'visible' });
  await s.sleep(2000);
  const conversation = tiroir.locator('.ci-row button.ci').first();
  if (await conversation.count()) {
    s.mark('telephone-conversation', 'Les conversations du compte y sont aussi.');
    await s.click(conversation);
    await reponses(s).first().waitFor({ state: 'visible', timeout: 30000 });
    await s.sleep(1200);
    const fil = p.locator('.main .scroll').first();
    await fil.evaluate((e) => { e.scrollTop = 0; });
    await s.sleep(1500);
    await s.scroll(420, fil);
    await s.sleep(2000);
  }
}

async function run(s, opts) {
  const ws = await preparer(s, opts), p = s.page;
  const corps = p.locator('.setbody'), sections = p.getByRole('navigation', { name: 'Sections des paramètres' });
  await p.goto(`${opts.base}/w/${ws}`, { waitUntil: 'load' });
  await s.sleep(800);

  s.mark('espace', "Les paramètres de l'espace : son nom, sa description, des consignes et le modèle utilisé.");
  await menu(s, 'Paramètres');
  await s.click(sections.getByRole('button').last());
  await corps.getByRole('textbox', { name: "Nom de l'espace" }).waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(corps, 'parametres-espace');
  await s.sleep(2500);
  s.mark('membres', "Le propriétaire y ajoute des membres et choisit leur rôle : lecteur, éditeur ou propriétaire.");
  const courriel = corps.getByRole('textbox', { name: 'Adresse e-mail à ajouter' });
  await s.move(courriel);
  await s.focus(corps.locator('.fld').filter({ has: p.getByRole('textbox', { name: 'Adresse e-mail à ajouter' }) }), 'membres');
  await s.sleep(2500);

  s.mark('notifications', 'Chaque type de notification peut être coupé.');
  await s.click(sections.getByRole('button', { name: 'Notifications' }));
  const premier = corps.getByRole('switch').first();
  await premier.waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(corps, 'reglages-notifications');
  await s.sleep(1500);
  const depart = await premier.getAttribute('aria-checked');
  for (const attendu of [depart === 'true' ? 'false' : 'true', depart]) {
    await s.click(premier);
    await jusqua(s, async () => (await premier.getAttribute('aria-checked')) === attendu, "l'interrupteur ne change pas", 20000);
    await s.sleep(900);
  }
  s.mark('cloche', 'La cloche rassemble les notifications.');
  await s.click(p.locator('button.bell'));
  const panneau = p.getByRole('dialog', { name: 'Notifications' });
  await panneau.waitFor({ state: 'visible' });
  await jusqua(s, async () => !(await panneau.locator('.spin').count()), 'les notifications ne se chargent pas', 20000);
  await s.focus(panneau, 'cloche');
  await s.sleep(2200);
  await s.click(p.locator('button.bell'));

  s.mark('limite', "Les modèles sont gratuits, mais limités par jour : cette page compte les appels.");
  await s.click(sections.getByRole('button', { name: 'Utilisation et limite' }));
  await corps.getByRole('heading', { name: 'Par modèle' }).waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(corps, 'utilisation');
  await s.sleep(2800);

  s.mark('apparence', "L'affichage se règle aussi : étapes, questions proposées, mode de réponse habituel.");
  await s.click(sections.getByRole('button', { name: 'Apparence et comportement' }));
  await s.focus(corps, 'apparence');
  await s.sleep(2200);
  s.mark('sombre', 'Le thème sombre.');
  await s.click(corps.getByRole('radio', { name: 'Sombre' }));
  await s.sleep(2000);
  const chats = (await api(s, 'GET', `/rag/chat/${ws}/chats`)).chats;
  if (chats.length) {
    await s.click(p.getByRole('complementary', { name: 'Navigation' }).locator('.ci-row button.ci').first());
    await reponses(s).first().waitFor({ state: 'visible', timeout: 30000 });
    await s.sleep(2500);
  }
  s.mark('fin-ordinateur'); // le montage s'arrête ici et enchaîne avec 14-reglages-telephone

  // Le téléphone commence en thème clair ; la session revient aussi au clair pour les scènes relancées ensuite.
  await p.evaluate(() => localStorage.setItem('theme', 'light'));
  const state = await p.context().storageState({ path: opts.state });
  if (!state.cookies.length) throw new Error('Session absente.');
  await scene('14-reglages-telephone', { ...opts, viewport: { width: 390, height: 844 }, scale: 2.5 }, (t) => telephone(t, opts, ws));
}
module.exports = { name: '14-reglages', needs: ['01', '02', '09'], run };
