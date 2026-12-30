// Ce que le site répond quand les documents ne suffisent pas, et quand la question est hors sujet.
const { preparer, nouvelle, poser } = require('./commun-a');

module.exports = {
  name: '05-limites',
  needs: ['compte', 'exemples de la HAS', '2 questions'],
  async run(s, opts) {
    const p = s.page, ws = await preparer(s);
    await nouvelle(s, ws);
    s.mark('absente', "Une question de santé dont la réponse n'est pas dans les documents.");
    await s.focus(p.locator('.composer'), 'absente');
    const r = await poser(s, 'absente', opts.q05 || "Dans quel délai après le début des symptômes peut-on réaliser une thrombolyse pour un AVC ischémique ?");
    s.mark('reponse-absente', 'Voici ce que le site répond.');
    const avis = r.locator('.notfound');
    await s.focus(r, 'reponse-absente');
    await s.sleep(3500);
    if (await avis.count()) { s.mark('avis', "Un encadré dit ce qui a été cherché, sans résultat."); await s.focus(avis, 'avis'); await s.move(avis); await s.sleep(2500); }

    await nouvelle(s, ws);
    s.mark('hors-sujet', 'Une question sans rapport avec la santé.');
    await s.focus(p.locator('.composer'), 'hors-sujet');
    const r2 = await poser(s, 'hors-sujet', opts.q05b || 'Quelle est la meilleure recette de tajine aux pruneaux ?');
    s.mark('reponse-hors-sujet', 'Voici ce que le site répond.');
    await s.focus(r2, 'reponse-hors-sujet');
    await s.sleep(3500);
  },
};
