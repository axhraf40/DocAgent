// Outils connectés : trois serveurs proposés par le site, ce que voit l'assistant, les réglages et l'interrupteur.
const { api, preparer, menu, option, interrupteur, message, jusqua } = require('./commun-b');
const SERVEURS = ['pubmed', 'essais', 'openfda'];
const OUTILS = { pubmed: 'pubmed_search_articles', essais: 'clinicaltrials_search_studies', openfda: 'openfda_drug_profile' };

const carte = (s, nom) => s.page.getByRole('region', { name: `Serveur ${nom}`, exact: true });

/** Règle un outil sur Auto ou Demander, après la lecture de ce que recevra l'assistant. */
async function regler(s, serveur, outil, choix) {
  const ligne = carte(s, serveur).getByRole('listitem').filter({ has: s.page.getByRole('radiogroup', { name: `Réglage de ${outil}`, exact: true }) });
  await s.click(ligne.getByRole('radio', { name: choix, exact: true }));
  const boite = s.page.getByRole('dialog', { name: `Activer ${outil}` });
  await boite.waitFor({ state: 'visible' });
  await s.focus(boite, `accord-${serveur}`);
  await s.sleep(2200);
  await s.click(boite.getByRole('button', { name: choix === 'Auto' ? 'Activer sans demander' : 'Activer et demander' }));
  await ligne.getByRole('radio', { name: choix, exact: true, checked: true }).waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(ligne, `reglage-${serveur}`);
  await s.sleep(1300);
}

/** Remplit la fenêtre avec la proposition du site et connecte. --set <nom>=<adresse> remplace l'adresse, pour les essais seulement. */
async function connecterServeur(s, opts, nom) {
  const boite = s.page.getByRole('dialog', { name: 'Ajouter un serveur MCP' });
  await boite.waitFor({ state: 'visible' });
  const autre = option(opts, nom);
  if (autre) {
    await boite.getByRole('textbox', { name: 'Adresse' }).fill(autre);
    if (/^http:\/\/(localhost|127\.)/.test(autre)) await boite.getByRole('checkbox', { name: 'Autoriser cette adresse locale' }).check();
  }
  await s.sleep(1200);
  await s.click(boite.getByRole('button', { name: 'Connecter', exact: true }));
  await s.wait(`connexion-${nom}`, (ms) => jusqua(s, async () => {
    const refus = boite.getByRole('alert');
    if (await refus.count()) throw new Error(`Connexion à ${nom} refusée : ${await refus.first().innerText()}`);
    return carte(s, nom).isVisible();
  }, `le serveur ${nom} ne répond pas`, ms));
  await boite.waitFor({ state: 'detached' });
  await s.focus(carte(s, nom), `serveur-${nom}`);
  await s.sleep(1200);
}

async function run(s, opts) {
  const ws = await preparer(s, opts), p = s.page;
  // Relancée seule, la scène repart sans ces trois serveurs.
  for (const x of (await api(s, 'GET', `/workspaces/${ws}/mcp/servers`)).servers)
    if (SERVEURS.includes(x.name)) await api(s, 'DELETE', `/workspaces/${ws}/mcp/servers/${x.id}`);
  await p.goto(`${opts.base}/w/${ws}`, { waitUntil: 'load' });
  await s.sleep(800);

  s.mark('outils', "L'assistant peut aussi utiliser des services extérieurs, reliés par la norme ouverte MCP.");
  await menu(s, 'Outils connectés');
  const propositions = p.getByRole('region', { name: 'Serveurs à essayer' }), ajouter = p.getByRole('button', { name: 'Ajouter un serveur' });
  await ajouter.waitFor({ state: 'visible' });
  await s.sleep(1500);
  // Un autre serveur est déjà relié : les propositions sont alors dans la fenêtre d'ajout.
  const vide = await propositions.isVisible();
  if (!vide) await s.click(ajouter);
  if (await propositions.getByRole('button', { name: 'Choisir canva' }).count()) console.warn('  Canva est encore proposé : cette version du site est ancienne, à mettre à jour avant de filmer.');
  s.mark('propositions', 'Trois serveurs sont proposés : PubMed, ClinicalTrials.gov et openFDA.');
  await s.move(propositions);
  await s.focus(propositions, 'propositions');
  await s.sleep(2500);
  s.mark('prudence', "Ils sont tenus par un développeur indépendant, pas par ces organismes. N'y mettez jamais le nom d'un patient.");
  await s.focus(propositions.locator('p.cap'), 'avertissement');
  await s.sleep(3000);

  s.mark('ajout', "Un clic remplit le nom et l'adresse ; il reste à confirmer.");
  await s.click(propositions.getByRole('button', { name: 'Choisir pubmed' }));
  await connecterServeur(s, opts, 'pubmed');
  s.mark('coupes', 'Le serveur est relié, mais tous ses outils sont désactivés au départ.');
  await s.focus(carte(s, 'pubmed'), 'outils-coupes');
  await s.sleep(2200);

  s.mark('lecture', "L'œil montre ce que voit l'assistant : la description et les données demandées.");
  await s.click(carte(s, 'pubmed').getByRole('button', { name: `Détails de ${OUTILS.pubmed}`, exact: true }));
  const details = p.getByRole('dialog', { name: OUTILS.pubmed, exact: true });
  await details.waitFor({ state: 'visible' });
  await s.focus(details, 'ce-que-voit-l-assistant');
  await s.sleep(2800);
  await s.click(details.getByRole('button', { name: 'Fermer' }));
  s.mark('auto', "Réglé sur Auto, l'outil est appelé sans demander l'accord à chaque fois.");
  await regler(s, 'pubmed', OUTILS.pubmed, 'Auto');

  s.mark('essais', 'Même chose pour les essais cliniques : on ajoute le serveur et on active la recherche.');
  for (const nom of SERVEURS.slice(1)) {
    if (nom === 'openfda') s.mark('demander', "Pour openFDA, l'outil est réglé sur Demander : l'assistant devra demander l'accord avant chaque appel.");
    await s.click(ajouter);
    await s.click(p.getByRole('dialog').getByRole('button', { name: `Choisir ${nom}` }));
    await connecterServeur(s, opts, nom);
    await regler(s, nom, OUTILS[nom], nom === 'openfda' ? 'Demander' : 'Auto');
  }

  s.mark('interrupteur', "L'interrupteur coupe un serveur entier, sans perdre ses réglages.");
  const c = carte(s, 'openfda'), nom = 'Utiliser le serveur openfda', bouton = c.getByRole('switch', { name: nom });
  for (const actif of [false, true]) {
    await s.click(interrupteur(c, nom));
    await jusqua(s, async () => (await bouton.isChecked()) === actif, "l'interrupteur ne change pas", 20000);
    await s.focus(c.locator('.row').first(), actif ? 'serveur-actif' : 'serveur-coupe');
    await s.sleep(1500);
  }
}
module.exports = { name: '10-connecteurs', needs: ['01', '02'], run, OUTILS };
