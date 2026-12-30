// Compétences : le catalogue, trois installations, puis une compétence écrite à l'écran.
const { api, preparer, menu, interrupteur, message, taper } = require('./commun-b');
const CATALOGUE = ['fiche-de-synthese', 'articles-recents', 'essais-cliniques'];
const PERSO = {
  name: 'trois-points',
  description: "Répond en trois points courts, du plus important au moins important. À utiliser quand on demande l'essentiel en trois points.",
  body: "1. Donner trois points numérotés, une ou deux phrases chacun.\n2. Garder la source de chaque point.\n3. Écrire « non précisé » si les documents ne répondent pas.",
};

async function run(s, opts) {
  const ws = await preparer(s, opts), p = s.page;
  // Relancée seule, la scène repart d'un espace sans ces compétences.
  for (const k of (await api(s, 'GET', `/workspaces/${ws}/skills`)).skills)
    if (k.can_edit && [...CATALOGUE, PERSO.name].includes(k.name)) await api(s, 'DELETE', `/workspaces/${ws}/skills/${k.id}`);
  await p.goto(`${opts.base}/w/${ws}`, { waitUntil: 'load' });
  await s.sleep(800);

  s.mark('catalogue', 'Le catalogue propose des compétences : des consignes prêtes pour un genre de demande.');
  await menu(s, 'Catalogue');
  const liste = p.getByRole('list', { name: 'Compétences du catalogue' });
  await liste.waitFor({ state: 'visible' });
  await s.focus(liste, 'catalogue');
  await s.sleep(2200);

  s.mark('lire-competence', "Avant d'installer une compétence, on peut lire son texte en entier.");
  await s.click(liste.getByRole('button', { name: /^\/fiche-de-synthese/ }));
  const fiche = p.getByRole('dialog', { name: '/fiche-de-synthese' });
  await fiche.locator('pre').waitFor({ state: 'visible' });
  await s.focus(fiche, 'texte-competence');
  await s.sleep(2800);
  s.mark('installer', "Un clic l'ajoute à l'espace.");
  await s.click(fiche.getByRole('button', { name: 'Installer' }));
  await message(s, '/fiche-de-synthese ajoutée');
  await s.sleep(1200);
  s.mark('installer-outils', "Deux autres compétences serviront avec les outils connectés : articles récents et essais cliniques.");
  for (const nom of CATALOGUE.slice(1)) {
    await s.click(liste.getByRole('button', { name: `Installer ${nom}` }));
    await message(s, `/${nom} ajoutée`);
    await s.focus(liste.getByRole('listitem').filter({ hasText: '/' + nom }), 'installee-' + nom);
    await s.sleep(900);
  }

  s.mark('ecrire', 'On peut aussi écrire sa propre compétence.');
  await menu(s, 'Compétences');
  await p.getByRole('list', { name: "Compétences de l'espace" }).waitFor({ state: 'visible' });
  await s.sleep(1200);
  await s.click(p.getByRole('button', { name: 'Nouvelle compétence' }));

  s.mark('controle', 'Le site contrôle la saisie : ce nom contient une majuscule et une espace, il est refusé.');
  const nom = p.getByRole('textbox', { name: 'Nom' });
  await s.type(nom, 'Trois points');
  const alerte = p.locator('#sk-name-h + .issues .err').first();
  await alerte.waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(alerte, 'nom-refuse');
  await s.sleep(2000);
  await s.click(nom);
  await p.keyboard.press('ControlOrMeta+A');
  await taper(s, PERSO.name);
  await alerte.waitFor({ state: 'detached', timeout: 20000 });

  s.mark('description', "La description dit quand l'utiliser : l'assistant la lit pour décider.");
  await s.type('#sk-desc', PERSO.description, 18);
  await s.focus('#sk-desc', 'description');
  await s.sleep(1500);
  s.mark('consignes', 'Les consignes disent comment répondre.');
  await s.type('#sk-body', PERSO.body, 18);
  await s.focus('#sk-body', 'consignes');
  await s.sleep(1800);
  s.mark('portee', "Elle peut rester personnelle, ou servir à tous les membres de l'espace.");
  const portee = p.getByRole('group', { name: "Qui peut l'utiliser" });
  await s.move(portee);
  await s.focus(portee, 'portee');
  await s.sleep(1800);
  await s.click(p.getByRole('button', { name: 'Enregistrer', exact: true }));
  await message(s, `/${PERSO.name} est prête`);

  s.mark('activation', "Chaque compétence s'active ou se coupe avec son interrupteur.");
  const ligne = p.getByRole('list', { name: 'Vos compétences' }).getByRole('listitem').filter({ hasText: '/' + PERSO.name });
  await ligne.waitFor({ state: 'visible' });
  await s.focus(ligne, 'ma-competence');
  const bouton = interrupteur(ligne, `Utiliser /${PERSO.name}`);
  await s.click(bouton);
  await ligne.getByText('Désactivée').waitFor({ state: 'visible' });
  await s.sleep(1500);
  await s.click(bouton);
  await ligne.getByText('Désactivée').waitFor({ state: 'detached' });
  await s.sleep(1200);
  s.mark('actions', "Son menu permet de la modifier, de l'exporter ou de l'envoyer à l'administrateur pour le catalogue.");
  await s.click(ligne.getByRole('button', { name: `Actions pour ${PERSO.name}` }));
  await s.focus(p.getByRole('menu'), 'menu-competence');
  await s.sleep(2200);
  await p.keyboard.press('Escape');
}
module.exports = { name: '08-competences', needs: ['01'], run, PERSO };
