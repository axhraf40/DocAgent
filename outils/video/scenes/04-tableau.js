// La grille colorée du risque rénal : une réponse qui dépend de l'image, puis la page pour comparer.
const { preparer, nouvelle, poser, montrer, sources, trouver, volet, pageAffichee } = require('./commun-a');

module.exports = {
  name: '04-tableau',
  needs: ['compte', 'exemples de la HAS', '1 question'],
  async run(s, opts) {
    const p = s.page, ws = await preparer(s), guide = await trouver(s, ws, /rénale chronique.*guide|mrc-guide/i);
    await s.page.evaluate(() => localStorage.setItem('docagent_pane', '900')); // volet large, pour lire la grille
    await nouvelle(s, ws);
    s.mark('question', 'La réponse à cette question se lit dans une grille en couleurs.');
    await s.focus(p.locator('.composer'), 'question');
    const r = await poser(s, 'reponse', opts.q04 || "Selon la grille de risque du guide de la HAS sur la maladie rénale chronique, quel est le niveau de risque avec un DFG de 90 ou plus, pour une albuminurie A2 puis A3 ?");
    s.mark('reponse', 'Voici la réponse du site, à comparer avec la grille.');
    await s.focus(r, 'reponse');
    await s.sleep(3500);

    const pastille = sources(r).filter({ hasText: /p\.\s?16\b/ });
    s.mark('comparer', 'On ouvre la page 16 du guide pour comparer.');
    if (await pastille.count()) {
      await montrer(s, pastille.first(), 350);
      await s.focus(pastille.first(), 'pastille');
      await s.click(pastille.first());
    } else { // la page citée est une autre : la page 16 est ouverte depuis le guide
      s.note('page16', 'non citée par la réponse');
      await s.goto(new URL(p.url()).pathname + `?src=d:${guide.id}&tab=doc`);
      const numero = volet(s).getByRole('textbox', { name: 'Numéro de page' });
      await s.click(numero);
      await numero.fill('16');
      await p.keyboard.press('Enter');
    }
    const image = await pageAffichee(s, 16);
    await montrer(s, image, 20);
    await s.focus(image, 'page');
    await s.sleep(2500);
    s.mark('grille', 'La grille du guide : une couleur par niveau de risque.');
    await s.focus(grille(image), 'grille');
    await s.sleep(4500);
  },
};

/** Cadre de la grille dans l'image de la page 16 (place mesurée sur la page). */
function grille(image) {
  const cadre = {
    first: () => cadre,
    async boundingBox() {
      const b = await image.locator('img').boundingBox();
      return { x: b.x + b.width * 0.07, y: b.y + b.height * 0.15, width: b.width * 0.86, height: b.height * 0.33 };
    },
  };
  return cadre;
}
