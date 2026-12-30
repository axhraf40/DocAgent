// L'espace « Démonstration » : dépôt d'un PDF public, exemples de la HAS, lecture d'un document.
const path = require('path'), fs = require('fs');
const { ESPACE, appel, connecter, documents, espace, montrer, pageAffichee, volet, fermerVolet } = require('./commun-a');

module.exports = {
  name: '02-documents',
  needs: ['--set pdf=<fichier PDF public, absent de la bibliothèque pour voir une vraie lecture>'],
  async run(s, opts) {
    const p = s.page, pdf = opts.pdf && path.resolve(opts.pdf);
    if (!pdf || !fs.existsSync(pdf)) throw new Error('Indiquez un PDF public : --set pdf=<chemin>');
    await s.goto('/');
    await connecter(s);
    let e = await espace(s);
    if (e) { // scène relancée : le fichier déposé la dernière fois est retiré, pour refaire un vrai dépôt
      for (const d of await documents(s, e.id)) if (!d.example && d.original_filename === path.basename(pdf)) await appel(s, 'DELETE', `/documents/${d.id}`);
    }
    await s.goto('/');

    if (!e) {
      s.mark('espace', 'Un espace réunit des documents et leurs conversations.');
      await s.click(p.getByRole('button', { name: 'Nouvel espace' }));
      const boite = p.getByRole('dialog');
      await s.type(boite.getByRole('textbox'), ESPACE);
      await s.focus(boite, 'espace');
      await s.sleep(1200);
      await s.click(boite.locator('.btn.pri'));
      await p.waitForURL(/\/w\/\d+/);
      e = await espace(s);
    } else {
      s.mark('espace', 'Un espace réunit des documents et leurs conversations.');
      await s.focus(p.getByRole('link', { name: new RegExp(ESPACE) }).first(), 'espace');
      await s.click(p.getByRole('link', { name: new RegExp(ESPACE) }).first());
      await p.waitForURL(/\/w\/\d+/);
    }
    await s.sleep(1500);
    await s.click(p.getByRole('navigation').or(p.locator('aside.sb')).getByRole('button', { name: /^Documents/ }));
    await p.getByRole('heading', { name: 'Documents', exact: true }).waitFor();
    await p.locator('table.docs, .drop').first().waitFor();

    s.mark('publics', 'Le site demande de ne déposer que des documents publics, jamais un dossier de patient.');
    await s.focus(p.getByText(/Ajoutez seulement des documents publics/), 'publics');
    await s.move(p.getByText(/Ajoutez seulement des documents publics/));
    await s.sleep(3000);

    s.mark('depot', 'On dépose un PDF public.');
    const avant = new Set((await documents(s, e.id)).map((d) => d.id)), debut = Date.now();
    const choix = p.waitForEvent('filechooser');
    await s.click(p.getByRole('button', { name: /^(Choisir des fichiers|Ajouter des documents)$/ }).last());
    await (await choix).setFiles(pdf);
    await p.locator('table.docs').waitFor({ timeout: 60000 });
    let ajoute;
    while (!(ajoute = (await documents(s, e.id)).find((d) => !avant.has(d.id)))) {
      if (Date.now() - debut > 60000) throw new Error("Le PDF n'a pas été ajouté : il est peut-être déjà dans l'espace parmi les exemples.");
      await s.sleep(500);
    }
    // le titre change quand la première page est lue : la ligne est retrouvée par son nom du moment
    const etat = async () => (await documents(s, e.id)).find((d) => d.id === ajoute.id);
    const ligne = (d) => p.getByRole('row').filter({ has: p.getByRole('button', { name: `Actions pour ${d.display_name}`, exact: true }) }).first();
    await ligne(await etat()).waitFor({ timeout: 15000 }).catch(() => {});
    if (await ligne(await etat()).count()) await s.focus(ligne(await etat()), 'depot');
    await s.sleep(2000);

    s.mark('lecture', 'Le texte est lu en premier, puis chaque page est lue comme une image.');
    let texte = false;
    await s.wait('lecture', async (max) => {
      const fin = Date.now() + max;
      for (;;) {
        const d = await etat();
        if (!texte && d.page_count && d.chunk_count >= d.page_count) { texte = true; s.note('texte_ms', Date.now() - debut); }
        if (['indexed', 'failed'].includes(d.status)) { ajoute = d; break; }
        if (Date.now() > fin) throw new Error("La lecture du PDF n'est pas finie après 5 minutes.");
        await s.sleep(400);
      }
      await ligne(ajoute).getByText(/^(Prêt|Lecture incomplète|Échec)$/).first().waitFor({ timeout: 15000 });
    });
    s.note('lecture_ms', Date.now() - debut);
    s.note('pages', `${ajoute.pages_read} sur ${ajoute.useful_pages}`);
    const complet = ajoute.status === 'indexed' && ajoute.pages_read >= ajoute.useful_pages;
    s.mark('pret', complet ? 'Le document est prêt : toutes ses pages utiles sont lues.' : `Le site indique le nombre de pages lues : ${ajoute.pages_read} sur ${ajoute.useful_pages}.`);
    await s.focus(ligne(ajoute), 'pret');
    await s.move(ligne(ajoute));
    await s.sleep(2500);

    const lesExemples = async () => (await documents(s, e.id)).filter((d) => d.example && d.id !== ajoute.id);
    if (!(await lesExemples()).length) {
      s.mark('exemples', 'Un bouton ajoute les documents publics de la HAS fournis avec le site.');
      const exemples = p.getByRole('button', { name: 'Exemples de la HAS' });
      await s.focus(exemples, 'exemples');
      await s.click(exemples);
      await s.sleep(1800);
      await s.click(p.getByRole('dialog').getByRole('button', { name: 'Ajouter', exact: true }));
      await s.wait('exemples', async (max) => {
        const fin = Date.now() + max;
        const prets = async () => { const l = await lesExemples(); return l.length > 0 && l.every((d) => d.status === 'indexed'); };
        while (!(await prets())) {
          if (Date.now() > fin) throw new Error('Les exemples ne sont pas prêts après 5 minutes.');
          await s.sleep(1000);
        }
        await p.getByText('Lecture en cours').first().waitFor({ state: 'detached', timeout: 15000 });
      });
    }
    const n = (await documents(s, e.id)).length;
    await montrer(s, p.locator('table.docs'), 200);
    s.mark('liste', `L'espace contient ${n} documents, avec leur éditeur, leur date et leurs pages lues.`);
    await s.focus(p.locator('table.docs'), 'liste');
    await s.sleep(3000);

    s.mark('recherche', 'La liste se filtre en tapant un mot.');
    const filtre = p.getByRole('textbox', { name: 'Rechercher un document' });
    await s.type(filtre, 'rénale', 90);
    await s.focus(p.locator('table.docs'), 'recherche');
    await s.sleep(2000);

    s.mark('ouvrir', 'Un clic ouvre la fiche du document.');
    await s.click(p.locator('table.docs tbody tr').first());
    await volet(s).getByRole('button', { name: 'Ouvrir le document' }).waitFor();
    await s.focus(volet(s), 'ouvrir');
    await s.sleep(2500);
    await s.click(volet(s).getByRole('button', { name: 'Ouvrir le document' }));
    s.mark('page', "Chaque page s'affiche telle qu'elle est imprimée.");
    await s.focus(await pageAffichee(s, 1), 'page');
    await s.sleep(1800);
    await s.click(volet(s).getByRole('button', { name: 'Page suivante' }));
    await pageAffichee(s, 2);
    await s.sleep(2000);
    s.mark('texte-lu', 'Sous la page : le texte que le site en a tiré.');
    const lu = volet(s).getByText('Texte lu', { exact: true });
    await montrer(s, lu, 60);
    await s.focus(volet(s), 'texte-lu');
    await s.sleep(2500);
    await fermerVolet(s);
    await s.sleep(500);
  },
};
