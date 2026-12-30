// Historique : retrouver une conversation, la renommer, copier une réponse, supprimer une conversation d'essai. Aucune question posée.
const { api, preparer, sansAccent, taper, zone, reponses, message, jusqua } = require('./commun-b');
const { QUESTION } = require('./12-questions');
const NOM = 'À relire avant l\'examen';

async function run(s, opts) {
  const ws = await preparer(s, opts, { documents: true }), p = s.page;
  await p.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(opts.base).origin });
  const chats = (await api(s, 'GET', `/rag/chat/${ws}/chats`)).chats;
  if (chats.length < 2) throw new Error("Il faut au moins deux conversations dans l'espace : lancez d'abord les scènes 09 et 12.");
  const principal = chats.find((c) => /fiche-de-synthese/.test(c.title)) || chats.find((c) => c.title === NOM) || chats.find((c) => c.title !== QUESTION);
  // La conversation supprimée est celle de la scène 12 ; à défaut, la plus ancienne.
  const essai = chats.find((c) => c.title === QUESTION && c.id !== principal.id) || chats.filter((c) => c.id !== principal.id).pop();
  const mots = principal.title.replace(/^\/\S+\s*/, '').split(/[^\p{L}]+/u).filter((m) => m.length > 4);
  const cherche = mots.includes('rénale') ? 'renale' : sansAccent(mots[0] || principal.title.slice(0, 8));
  await p.goto(`${opts.base}/w/${ws}`, { waitUntil: 'load' });
  const nav = p.getByRole('complementary', { name: 'Navigation' });
  const ligne = (titre) => nav.locator('.ci-row').filter({ has: p.getByRole('button', { name: titre, exact: true }) }).first();
  await ligne(principal.title).waitFor({ state: 'visible', timeout: 20000 });
  await s.sleep(800);

  s.mark('liste', 'Les conversations restent dans le menu, rangées par date.');
  await s.move(ligne(chats[0].title));
  await s.focus(nav.locator('.list'), 'conversations');
  await s.sleep(2200);

  s.mark('recherche', 'Ctrl+K ouvre la recherche : conversations, documents, questions et actions.');
  await p.keyboard.press('Control+k');
  const palette = p.getByRole('dialog', { name: 'Rechercher' });
  await palette.waitFor({ state: 'visible' });
  await s.focus(palette, 'palette');
  await s.sleep(1800);
  await taper(s, cherche, 70);
  s.mark('resultats', 'Elle ne tient pas compte des accents.');
  await s.focus(palette, 'resultats');
  await s.sleep(2000);
  await s.click(palette.getByRole('option').filter({ hasText: principal.title }).first());
  await reponses(s).first().waitFor({ state: 'visible', timeout: 30000 });
  await s.sleep(1200);

  s.mark('renommer', 'Une conversation peut être renommée.');
  await s.move(ligne(principal.title));
  await s.click(ligne(principal.title).getByRole('button', { name: `Actions pour ${principal.title}` }));
  await s.sleep(900);
  await s.click(p.getByRole('menuitem', { name: 'Renommer' }));
  const boite = p.getByRole('dialog', { name: 'Renommer la conversation' });
  await s.click(boite.getByRole('textbox', { name: 'Nom' }));
  await p.keyboard.press('ControlOrMeta+A');
  await taper(s, NOM);
  await s.focus(boite, 'nouveau-nom');
  await s.sleep(900);
  await s.click(boite.getByRole('button', { name: 'Renommer' }));
  await ligne(NOM).waitFor({ state: 'visible', timeout: 20000 });
  await s.focus(ligne(NOM), 'renommee');
  await s.sleep(1600);

  s.mark('copier', 'Sous chaque réponse, un bouton la copie avec la liste de ses sources.');
  const copier = reponses(s).last().getByRole('button', { name: 'Copier avec les sources' });
  await copier.evaluate((e) => e.scrollIntoView({ block: 'center' }));
  await s.sleep(400);
  await s.move(copier);
  await s.focus(copier, 'copier');
  await s.sleep(900);
  await s.click(copier);
  await message(s, 'Copié avec les sources');
  await s.sleep(1500);
  const texte = await p.evaluate(() => navigator.clipboard.readText());
  s.mark('coller', /\nSources\n/.test(texte) ? 'Collée ici pour voir : le texte, puis les sources.' : 'Collé ici pour voir le texte copié.');
  await s.click(zone(s));
  await p.keyboard.press('ControlOrMeta+V');
  await jusqua(s, async () => (await zone(s).inputValue()).length > 0, "rien n'a été collé", 10000);
  await zone(s).evaluate((e) => { e.scrollTop = e.scrollHeight; });
  await s.focus('.composer', 'colle');
  await s.sleep(2500);
  await p.keyboard.press('ControlOrMeta+A');
  await p.keyboard.press('Delete');
  await s.sleep(500);

  s.mark('supprimer', "Une conversation d'essai peut être supprimée, après confirmation.");
  await s.move(ligne(essai.title));
  const lignes = nav.locator('.ci-row'), avant = await lignes.count();
  await s.click(ligne(essai.title).getByRole('button', { name: `Actions pour ${essai.title}` }));
  await s.sleep(900);
  await s.click(p.getByRole('menuitem', { name: 'Supprimer' }));
  const accord = p.getByRole('dialog', { name: 'Supprimer cette conversation ?' });
  await s.focus(accord, 'confirmer');
  await s.sleep(2000);
  await s.click(accord.getByRole('button', { name: 'Supprimer' }));
  await jusqua(s, async () => (await lignes.count()) < avant, "la conversation n'est pas supprimée", 20000);
  s.mark('supprimee', 'Elle a disparu de la liste.');
  await s.focus(nav.locator('.list'), 'liste-apres');
  await s.sleep(1800);
}
module.exports = { name: '13-historique', needs: ['01', '02', '09', '12'], run };
