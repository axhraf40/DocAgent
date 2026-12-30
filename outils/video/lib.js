// Enregistre des scènes du site : images en continu, position du curseur, clics et repères. Aucune image n'est retouchée.
const { chromium } = require('playwright'), fs = require('fs'), path = require('path');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Ouvre une scène. `out` : dossier des captures ; `state` : fichier de session (cookies) repris et enregistré à la fin. */
async function scene(name, { base, out, state, dark = false, executablePath, viewport = { width: 1536, height: 864 }, scale = 1.25 }, run) {
  const dir = path.join(out, name);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  const browser = await chromium.launch(executablePath ? { executablePath } : {});
  const context = await browser.newContext({ viewport, deviceScaleFactor: scale, locale: 'fr-FR', timezoneId: 'Africa/Casablanca',
    colorScheme: dark ? 'dark' : 'light', storageState: state && fs.existsSync(state) ? state : undefined });
  const page = await context.newPage();
  const t0 = Date.now(), log = { name, size: [viewport.width * scale, viewport.height * scale], scale, frames: [], events: [], errors: [] }, at = () => Date.now() - t0;
  let n = 0, mouse = { x: viewport.width / 2, y: 500 }, live = true, pause = false, shot = Promise.resolve();
  page.on('pageerror', (e) => log.errors.push({ t: at(), text: String(e) }));
  page.on('console', (m) => m.type() === 'error' && log.errors.push({ t: at(), text: m.text() }));
  page.on('response', (r) => r.status() >= 400 && log.errors.push({ t: at(), text: `${r.status()} ${new URL(r.url()).pathname}` }));
  let last = null;
  const grab = (async () => {
    while (live) {
      if (pause) { await sleep(25); continue; }
      const t = at();
      try {
        shot = page.screenshot({ type: 'jpeg', quality: 92, timeout: 1500 }); // une capture prise pendant un changement de page reste bloquée
        const b = await shot;
        if (!last || !b.equals(last)) { const f = String(n++).padStart(5, '0') + '.jpg'; fs.writeFileSync(path.join(dir, f), b); log.frames.push({ f, t }); last = b; }
      } catch { /* page en cours de chargement */ }
      await sleep(25);
    }
  })();
  const loc = (x) => (typeof x === 'string' ? page.locator(x).first() : x.first());
  const s = {
    page, sleep,
    /** repère utilisé au montage : début d'une idée, avec une phrase courte en français */
    mark: (id, text = '') => log.events.push({ t: at(), type: 'mark', id, text }),
    /** cadre d'un élément, pour un agrandissement ou une légende */
    async focus(target, id) { const b = await loc(target).boundingBox(); if (b) log.events.push({ t: at(), type: 'focus', id, box: b }); return b; },
    async goto(url) { pause = true; await shot.catch(() => {}); try { await page.goto(base + url, { waitUntil: 'load' }); } finally { pause = false; } await page.getByRole('main').first().waitFor({ timeout: 60000 }); await sleep(600); }, // jamais « networkidle » : les notifications gardent une connexion ouverte
    async move(target) {
      const l = loc(target);
      await l.waitFor({ state: 'visible', timeout: 20000 });
      await l.scrollIntoViewIfNeeded();
      const b = await l.boundingBox(), to = { x: b.x + b.width / 2, y: b.y + b.height / 2 }, from = mouse, ms = Math.min(700, 250 + Math.hypot(to.x - from.x, to.y - from.y) * 0.5);
      log.events.push({ t: at(), type: 'move', from, to, ms });
      await sleep(ms);
      await page.mouse.move(to.x, to.y);
      mouse = to;
      return l;
    },
    async click(target) { const l = await s.move(target); await sleep(120); log.events.push({ t: at(), type: 'click', at: mouse }); await l.click(); await sleep(350); },
    async type(target, text, delay = 35) { await s.click(target); log.events.push({ t: at(), type: 'type', text }); await page.keyboard.type(text, { delay }); await sleep(250); },
    /** attend la fin d'un travail réel ; le montage coupe cette attente et écrit sa vraie durée */
    async wait(id, until, timeout = 300000) {
      const start = at(); log.events.push({ t: start, type: 'wait', id });
      await until(timeout);
      log.events.push({ t: at(), type: 'waited', id, ms: at() - start });
    },
    async scroll(dy, target) { if (target) await s.move(target); for (let i = 0; i < 20; i++) { await page.mouse.wheel(0, dy / 20); await sleep(30); } await sleep(300); },
    note: (key, value) => log.events.push({ t: at(), type: 'note', key, value }),
  };
  let failure = null;
  try { await run(s); } catch (e) { failure = e; log.failed = String(e).slice(0, 500); }
  await sleep(700);
  live = false; await grab;
  log.duration = at();
  if (state) await context.storageState({ path: state });
  fs.writeFileSync(path.join(dir, 'log.json'), JSON.stringify(log));
  await browser.close();
  console.log(`${name} : ${log.frames.length} images, ${(log.duration / 1000).toFixed(1)} s, ${log.errors.length} erreurs${failure ? ', ÉCHEC ' + log.failed : ''}`);
  if (failure) throw failure;
  return log;
}
module.exports = { scene, sleep };
