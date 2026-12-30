// La même question posée à l'agent multimodal et à une recherche sur le texte seul.
const { preparer, montrer, volet, pageAffichee } = require('./commun-a');

module.exports = {
  name: '07-comparaison',
  needs: ['compte', 'exemples de la HAS', '1 comparaison (2 réponses)'],
  async run(s, opts) {
    const p = s.page, ws = await preparer(s);
    await s.goto(`/w/${ws}`);
    s.mark('ouvrir', 'La page Comparaison pose une question à deux méthodes.');
    await s.click(p.locator('aside.sb').getByRole('button', { name: /^Comparaison/ }));
    const champ = p.getByRole('textbox', { name: 'Question à comparer' });
    await champ.waitFor();
    await s.sleep(1200);
    s.mark('question', 'La réponse à cette question se trouve dans un schéma.');
    await s.type(champ, opts.q07 || "Dans la démarche de prévention proposée par la HAS en 2026, que faire si le patient refuse de discuter de son risque cardiovasculaire ?", 22);
    await s.focus(p.locator('.composer'), 'question');
    await s.sleep(700);
    await s.click(p.getByRole('button', { name: 'Comparer', exact: true }));
    const cotes = p.locator('.cmpside');
    await s.wait('comparaison', async (max) => {
      await cotes.nth(1).waitFor();
      await p.waitForFunction(() => {
        const r = [...document.querySelectorAll('.cmpside article.ans')];
        return r.length === 2 && r.every((a) => a.getAttribute('aria-busy') === 'false') && ![...document.querySelectorAll('.composer .cbar button')].some((b) => b.textContent.trim() === 'Arrêter');
      }, null, { timeout: max, polling: 200 });
    });
    const panne = p.locator('.cmpside .notice.err, .notice.err[role="alert"]');
    if (await panne.count()) throw new Error('Comparaison interrompue : ' + (await panne.first().innerText()).replace(/\s+/g, ' ').slice(0, 200));
    await montrer(s, p.locator('.cmpg'), 60);
    s.mark('resultat', 'À gauche, les pages sont lues comme des images. À droite, seul le texte du PDF est utilisé.');
    await s.focus(p.locator('.cmpg'), 'resultat');
    await s.sleep(4000);
    s.mark('multimodal', "La réponse de l'agent multimodal.");
    await s.focus(cotes.nth(0), 'multimodal');
    await s.sleep(3000);
    s.mark('texte', 'La réponse avec le texte seul.');
    await s.focus(cotes.nth(1), 'texte');
    await s.sleep(3000);

    const citee = cotes.nth(0).locator('article.ans button.chip[data-ref]'), consultee = cotes.nth(0).locator('.cmps button.chip');
    const source = (await citee.count()) ? citee.first() : consultee.first();
    if (await source.count()) {
      s.mark('page', 'La page source permet de vérifier.');
      await montrer(s, source, 350);
      await s.click(source);
      await s.focus(await pageAffichee(s), 'page');
      await s.sleep(3000);
      await volet(s).getByRole('button', { name: 'Fermer le volet' }).click();
    }
    await s.sleep(500);
  },
};
