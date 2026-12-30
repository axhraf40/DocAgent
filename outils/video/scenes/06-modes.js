// Modes de réponse, modèle, documents consultés, puis une Recherche.
const { preparer, nouvelle, poser, montrer, derniere, sources, trouver, champ } = require('./commun-a');

module.exports = {
  name: '06-modes',
  needs: ['compte', 'exemples de la HAS', '1 question rapide et 1 recherche (sans=recherche pour la passer)'],
  async run(s, opts) {
    const p = s.page, ws = await preparer(s), doc = await trouver(s, ws, /conseils alimentaires/i);
    await nouvelle(s, ws);
    const menu = p.getByRole('menu'), mode = p.getByRole('button', { name: 'Mode de réponse' });
    const choisir = (nom) => s.click(menu.getByRole('menuitem', { name: nom }));

    s.mark('modes', 'Trois modes de réponse : Rapide, Approfondi et Recherche.');
    await s.click(mode);
    await s.focus(menu, 'modes');
    await s.sleep(3000);
    await choisir(/^Rapide/);
    await s.sleep(700);

    s.mark('modele', 'On peut choisir le modèle qui répond, ou laisser le choix automatique.');
    const modele = p.getByRole('button', { name: 'Modèle', exact: true });
    await s.click(modele);
    await menu.getByRole('menuitem').nth(1).waitFor();
    await s.focus(menu, 'modele');
    await s.move(menu.getByRole('menuitem').nth(1));
    await s.sleep(2500);
    await choisir(/^Automatique/);
    await s.sleep(700);

    s.mark('documents', 'On peut limiter la recherche à certains documents.');
    await s.click(p.getByRole('button', { name: /^Documents où chercher/ }));
    const boite = p.getByRole('dialog', { name: 'Documents où chercher' });
    await s.focus(boite, 'documents');
    await s.sleep(1200);
    const filtre = boite.getByRole('textbox', { name: 'Filtrer les documents' });
    if (await filtre.count()) await s.type(filtre, 'conseils', 80);
    await s.click(boite.locator('label', { hasText: doc.display_name }));
    await s.sleep(1500);
    await p.keyboard.press('Escape');
    await boite.waitFor({ state: 'detached' });
    await s.focus(p.locator('.composer'), 'choix');
    await s.sleep(1000);

    s.mark('rapide', 'Mode Rapide, dans un seul document.');
    const r = await poser(s, 'rapide', opts.q06 || "Quelle quantité de poisson gras apporte environ 1 g d'oméga-3 ?");
    await s.focus(r, 'rapide');
    await s.sleep(3000);
    if (opts.sans === 'recherche') return;

    await s.goto(`/w/${ws}`); // la page rechargée oublie le choix de documents
    await champ(s).waitFor();
    s.mark('recherche', 'Le mode Recherche découpe la question et rédige un rapport.');
    await s.click(mode);
    await choisir(/^Recherche/);
    let rapport, fini = false;
    const suivre = (async () => { // montre les questions prévues pendant l'attente
      const prevues = p.getByRole('list', { name: 'Questions de la recherche' });
      await prevues.waitFor({ timeout: 290000 });
      if (fini) return;
      s.mark('plan', 'Les questions prévues sont suivies une par une.');
      await s.focus(prevues, 'plan');
    })().catch(() => {});
    try {
      rapport = await poser(s, 'recherche', opts.q06b || "Quels examens de suivi la HAS prévoit-elle pour les pieds et pour les reins chez un adulte avec un diabète de type 2 ?");
    } catch (e) {
      const arreter = p.locator('.composer').getByRole('button', { name: 'Arrêter', exact: true });
      if (!(await arreter.count())) throw e;
      s.mark('recherche-longue', 'La recherche dépasse 5 minutes : on peut l\'arrêter.');
      await s.click(arreter);
      await arreter.waitFor({ state: 'detached', timeout: 30000 });
      await s.sleep(1500);
      return;
    } finally { fini = true; await Promise.race([suivre, s.sleep(100)]); }
    s.mark('rapport', (await sources(rapport).count()) ? 'Le rapport cite ses pages.' : 'Voici le rapport.');
    await s.focus(rapport, 'rapport');
    await s.sleep(3000);
    await montrer(s, derniere(s).locator('p, li, table').last(), 450);
    await s.sleep(2500);
  },
};
