// Enregistre une ou plusieurs scènes : node enregistrer.js --base http://localhost:3001 --out <dossier> --state <fichier> [--chrome <chemin>] [--set clé=valeur] 01 03 …
const fs = require('fs'), path = require('path');
const { scene } = require('./lib');

const opts = { base: 'http://localhost:3001', set: {} }, numeros = [], args = process.argv.slice(2);
const noms = { '--base': 'base', '--out': 'out', '--state': 'state', '--chrome': 'executablePath' };
while (args.length) {
  const a = args.shift();
  if (noms[a]) opts[noms[a]] = args.shift();
  else if (a === '--set') { const [, cle, valeur] = /^([^=]+)=([\s\S]*)$/.exec(args.shift() || '') || []; if (!cle) quitter('--set attend clé=valeur'); opts.set[cle] = valeur; }
  else if (/^\d+$/.test(a)) numeros.push(a.padStart(2, '0'));
  else quitter(`Option inconnue : ${a}`);
}
function quitter(texte) { console.error(texte); process.exit(2); }
if (!opts.out || !opts.state || !numeros.length) quitter('Usage : node enregistrer.js --base <adresse> --out <dossier> --state <fichier> [--chrome <chemin>] [--set clé=valeur] 01 03 …');
opts.base = opts.base.replace(/\/+$/, '');
opts.out = path.resolve(opts.out);
opts.state = path.resolve(opts.state);
fs.mkdirSync(opts.out, { recursive: true });
fs.mkdirSync(path.dirname(opts.state), { recursive: true });

(async () => {
  const dossier = path.join(__dirname, 'scenes'), bilan = [];
  for (const n of numeros) {
    const fichier = fs.readdirSync(dossier).find((f) => f.startsWith(n + '-') && f.endsWith('.js'));
    if (!fichier) { bilan.push(`${n} : ÉCHEC, scène introuvable`); continue; }
    try {
      const { name, run } = require(path.join(dossier, fichier));
      const choix = { ...opts.set, ...opts }; // chaque --set est aussi lu directement : opts.pdf ou opts.set.pdf
      const log = await scene(name, choix, (s) => run(s, choix));
      bilan.push(`${name} : réussie, ${(log.duration / 1000).toFixed(0)} s, ${log.errors.length} erreurs`);
    } catch (e) { bilan.push(`${n} : ÉCHEC, ${String(e.message || e).split('\n')[0]}`); }
  }
  console.log('\nRésumé\n' + bilan.join('\n'));
  process.exit(bilan.some((b) => b.includes('ÉCHEC')) ? 1 : 0);
})();
