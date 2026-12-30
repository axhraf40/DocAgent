// Une question, ses sources, ses étapes, puis une question de suite.
const { preparer, nouvelle, poser, montrer, sources, volet, pageAffichee, fermerVolet } = require('./commun-a');

module.exports = {
  name: '03-conversation',
  needs: ['compte', 'exemples de la HAS', '2 questions'],
  async run(s, opts) {
    const p = s.page, ws = await preparer(s);
    await nouvelle(s, ws);
    s.mark('question', 'On pose une question avec ses propres mots.');
    await s.focus(p.locator('.composer'), 'question');
    await s.sleep(1000);
    const r = await poser(s, 'reponse', opts.q03 || "Comment répartir les mesures d'automesure tensionnelle selon la règle des 3 de la HAS ?");
    s.mark('reponse', 'La réponse est rédigée à partir des documents.');
    await s.focus(r, 'reponse');
    await s.sleep(3000);

    if (!(await sources(r).count())) throw new Error('La réponse ne cite aucune page : relancez la scène.');
    s.mark('sources', 'Chaque pastille donne le document et la page.');
    await s.focus(sources(r).first(), 'sources');
    await s.move(sources(r).first());
    await s.sleep(2000);
    s.mark('page', "Un clic ouvre la page citée, telle qu'elle est imprimée.");
    await s.click(sources(r).first());
    await s.focus(await pageAffichee(s), 'page');
    await s.sleep(3000);
    await s.scroll(300, volet(s).locator('.pvimg'));
    await s.sleep(1800);
    await fermerVolet(s);

    const statut = r.locator('button.status');
    await montrer(s, statut);
    s.mark('etapes', "Le détail montre les recherches faites et le temps de chaque étape.");
    await s.click(statut);
    const etapes = r.getByRole('list', { name: 'Étapes' });
    await etapes.waitFor();
    await s.sleep(500);
    await s.focus(etapes, 'etapes');
    await s.sleep(3000);
    const controle = etapes.locator('li', { hasText: /Réponse comparée aux pages|Réponse non vérifiée/ }).last();
    if (await controle.count()) {
      const verifie = /comparée/.test(await controle.innerText());
      await montrer(s, controle, 300);
      s.mark('verification', verifie ? "Un contrôle compare la réponse aux pages citées." : 'Si le contrôle ne peut pas se faire, le site écrit que la réponse est non vérifiée.');
      await s.focus(controle, 'verification');
      await s.move(controle.locator('.tlabel'));
      await s.sleep(2500);
    } else s.note('verification', 'aucune étape de vérification');
    await montrer(s, statut);
    await s.click(statut);

    s.mark('suite', 'Une question de suite garde le fil de la conversation.');
    const r2 = await poser(s, 'suite', opts.q03b || 'Et chez un patient qui a déjà fait un AVC, quelles classes de médicaments privilégier ?');
    await s.focus(r2, 'suite');
    await s.sleep(3500);
  },
};
