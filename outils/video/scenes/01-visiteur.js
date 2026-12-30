// Un visiteur pose une question sans compte, puis crée le compte de démonstration.
const { COMPTE, champ, poser, sources, lire } = require('./commun-a');

module.exports = {
  name: '01-visiteur',
  needs: ["des documents prêts dans l'espace commun", '1 question'],
  async run(s, opts) {
    const p = s.page;
    await s.goto('/');
    await p.context().clearCookies();
    await p.evaluate(() => localStorage.clear());
    await s.goto('/');

    s.mark('accueil', "La page d'accueil s'ouvre sans compte.");
    await s.focus(p.getByRole('heading', { level: 1 }), 'accueil');
    await s.sleep(2500);
    s.mark('visiteur', 'Un visiteur peut poser 3 questions.');
    const reste = p.getByText(/Sans compte\s*:\s*encore/).first();
    await s.focus(reste, 'visiteur');
    await s.move(reste);
    await s.sleep(2000);

    await s.click(p.getByRole('link', { name: 'Poser une question' }));
    await champ(s).waitFor();
    s.mark('question', 'Il pose une question sur les documents de la HAS.');
    await s.focus(p.locator('.composer'), 'question');
    const r = await poser(s, 'reponse', opts.q01 || "À partir de quel tour de taille la HAS voit-elle un risque chez l'homme et chez la femme ?");
    s.mark('reponse', (await sources(r).count()) ? 'La réponse arrive avec les pages citées.' : 'La réponse arrive.');
    await s.focus(r, 'reponse');
    await s.sleep(3000);
    if (await sources(r).count()) { await s.focus(sources(r).first(), 'source'); await s.move(sources(r).first()); await s.sleep(1500); }

    s.mark('compteur', 'Le nombre de questions restantes est mis à jour.');
    const compteur = p.locator('.hint', { hasText: 'Sans compte' });
    await s.focus(compteur, 'compteur');
    await s.move(compteur);
    await s.sleep(2000);

    s.mark('connexion', 'Page de connexion.');
    await s.click(compteur.getByRole('link', { name: 'Se connecter' }));
    await p.getByRole('heading', { name: 'Se connecter' }).waitFor();
    await s.sleep(1500);
    const google = p.locator('.google');
    if (await google.count()) {
      await google.locator('iframe').first().waitFor({ timeout: 8000 }).catch(() => {});
      await s.sleep(800);
      s.mark('google', 'Deux choix : le compte Google ou une adresse e-mail.');
      await s.focus(google, 'google');
      await s.sleep(2000);
    }

    s.mark('inscription', 'On crée un compte de démonstration avec une adresse fictive.');
    await s.click(p.getByRole('link', { name: 'Créer un compte' }));
    await p.getByRole('heading', { name: 'Créer un compte' }).waitFor();
    const remplir = async (cible, texte) => { await s.click(cible); await p.keyboard.type(texte, { delay: 40 }); await s.sleep(250); }; // sans passer par s.type : rien dans le journal
    await remplir(p.getByLabel('Nom', { exact: true }), COMPTE.nom);
    await remplir(p.getByLabel('Adresse e-mail'), COMPTE.email);
    await remplir(p.getByLabel(/^Mot de passe/), COMPTE.motDePasse);
    await s.focus(p.locator('section.form form[action="/signup"]'), 'inscription');
    await s.sleep(1500);
    await s.click(p.getByRole('button', { name: 'Créer le compte' }));
    await p.waitForLoadState('load');
    await p.locator('main').first().waitFor();

    if (new URL(p.url()).pathname === '/signup') {
      const refus = await p.getByRole('alert').innerText();
      if (!/déjà/.test(refus)) throw new Error('Compte refusé : ' + refus);
      s.mark('compte-existant', 'Ce compte existe déjà : on se connecte.');
      await s.focus(p.getByRole('alert'), 'compte-existant');
      await s.sleep(1500);
      await s.click(p.getByRole('link', { name: 'Se connecter' }));
      await p.getByRole('heading', { name: 'Se connecter' }).waitFor();
      await remplir(p.getByLabel('Adresse e-mail'), COMPTE.email);
      await remplir(p.getByLabel(/^Mot de passe/), COMPTE.motDePasse);
      await s.click(p.getByRole('button', { name: 'Se connecter' }));
      await p.waitForLoadState('load');
    await p.locator('main').first().waitFor();
    }
    if ((await lire(s, '/auth/me')).email !== COMPTE.email) throw new Error("Le compte de démonstration n'est pas ouvert.");
    await p.getByRole('button', { name: 'Compte' }).waitFor();
    s.mark('compte', 'Le compte Démo est ouvert.');
    await s.focus(p.getByRole('button', { name: 'Compte' }), 'compte');
    await s.move(p.getByRole('button', { name: 'Compte' }));
    await s.sleep(2500);
  },
};
