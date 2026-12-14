#!/usr/bin/env node
// Verify a rocky-poc-interview board before handing it to the user.
//
//   node .agents/skills/rocky-poc-interview/scripts/check_board.mjs docs/poc/<topic>-interview.html [options]
//
// Static checks (always): every inline <script> passes `node --check`; no
// external URLs; no file://-unsafe APIs (getImageData, toDataURL, fetch, <audio>,
// alert/confirm/prompt); every ../../src/rocky_pet/assets/*.png path resolves and
// matches its declared cols x rows of 96 px tiles; the review/export hooks exist.
//
// Runtime checks (headless Chromium, skipped with --static-only): open the board
// via file:// and via http://127.0.0.1, then confirm zero exceptions / console
// errors / failed loads, every card has a stage + verdict pills + notes, all
// sprite sheets load, every card's demo() runs, notes survive a reload, and the
// copy + download buttons produce Markdown.
//
// Options:
//   --static-only         skip the browser
//   --no-http             only test file:// (skip the local HTTP server run)
//   --screenshot <png>    full-page screenshot of the file:// run (desktop width)
//   --mobile <png>        full-page screenshot at 390 px wide
//   --chrome <path>       browser binary (default: $CHROME_PATH, then chromium/google-chrome on PATH,
//                         then ~/.cache/ms-playwright)
//   --selftest-ms <n>     how long card demos run before errors are collected (default 9000)
//
// Exit code 0 = every check passed, 1 = at least one failure.

import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import vm from 'node:vm';
import { spawn, spawnSync } from 'node:child_process';

const argv = process.argv.slice(2);
const opt = (name, fallback = null) => { const i = argv.indexOf(name); return i >= 0 ? argv[i + 1] : fallback; };
const flag = (name) => argv.includes(name);
const file = argv.find((a, i) => !a.startsWith('--') && !(i > 0 && argv[i - 1].startsWith('--') && !['--static-only', '--no-http'].includes(argv[i - 1])));
if (!file) {
  console.error('usage: node check_board.mjs <board.html> [--static-only] [--no-http] [--screenshot out.png] [--mobile out.png] [--chrome path] [--selftest-ms n]');
  process.exit(2);
}
const abs = path.resolve(file);
if (!fs.existsSync(abs)) { console.error(`No such file: ${abs}`); process.exit(2); }
const html = fs.readFileSync(abs, 'utf8');
const results = [];
const pass = (section, msg) => results.push({ section, ok: true, msg });
const fail = (section, msg) => results.push({ section, ok: false, msg });
const warn = (section, msg) => results.push({ section, ok: true, warn: true, msg });
const lineAt = (idx) => html.slice(0, idx).split('\n').length;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ------------------------------------------------------------------ static ---
function staticChecks() {
  const S = 'static';
  // 1. inline scripts: node --check (and vm for an HTML-mapped line number)
  const scriptRe = /<script\b([^>]*)>([\s\S]*?)<\/script>/gi;
  let m, n = 0, inline = '';
  while ((m = scriptRe.exec(html))) {
    const attrs = m[1];
    const src = /\bsrc\s*=\s*["']([^"']+)["']/i.exec(attrs);
    if (src) {
      if (/^(https?:)?\/\//i.test(src[1])) fail(S, `external script ${src[1]} (boards must be zero-dependency)`);
      else warn(S, `script file ${src[1]}: keep runtime inline so the board stays one file`);
      continue;
    }
    if (/type\s*=\s*["']module["']/i.test(attrs)) warn(S, 'type="module" script: prefer a classic inline script on file://');
    n += 1;
    const code = m[2];
    inline += code;
    const startLine = lineAt(m.index + m[0].indexOf('>') + 1);
    const tmp = path.join(os.tmpdir(), `rocky-poc-board-${process.pid}-${n}.js`);
    fs.writeFileSync(tmp, code);
    const r = spawnSync(process.execPath, ['--check', tmp], { encoding: 'utf8' });
    fs.rmSync(tmp, { force: true });
    if (r.status === 0) {
      pass(S, `node --check passed for inline <script> #${n} (${code.split('\n').length} lines from HTML line ${startLine})`);
    } else {
      let where = '';
      try { new vm.Script(code, { filename: path.basename(abs), lineOffset: startLine - 1 }); } catch (e) { where = (e.stack || '').split('\n').slice(0, 2).join(' '); }
      fail(S, `node --check failed for inline <script> #${n}: ${where || r.stderr.trim()}`);
    }
  }
  if (!n) fail(S, 'no inline <script> found');

  // 2. zero external dependencies
  const ext = [...html.matchAll(/\b(?:src|href)\s*=\s*["']((?:https?:)?\/\/[^"']+)["']/gi)].map((x) => x[1]);
  const cssExt = [...html.matchAll(/(?:@import\s+(?:url\()?|url\()\s*["']?((?:https?:)?\/\/[^"')]+)/gi)].map((x) => x[1]);
  if (ext.length || cssExt.length) fail(S, `external resources: ${[...ext, ...cssExt].join(', ')}`);
  else pass(S, 'zero external URLs (no CDN scripts, stylesheets, fonts or images)');

  // 3. file://-unsafe APIs
  const FORBIDDEN = [
    [/\bgetImageData\s*\(/, 'getImageData() throws "tainted canvas" on file://'],
    [/\btoDataURL\s*\(/, 'toDataURL() throws on a tainted canvas'],
    [/\.toBlob\s*\(/, 'canvas.toBlob() throws on a tainted canvas'],
    [/\bfetch\s*\(/, 'fetch() cannot read local files on file://'],
    [/\bXMLHttpRequest\b/, 'XMLHttpRequest cannot read local files on file://'],
    [/<audio\b|new\s+Audio\s*\(/, 'use the Web Audio synth instead of <audio>/new Audio()'],
    [/\b(?:window\.)?(?:alert|confirm|prompt)\s*\(/, 'alert/confirm/prompt block the page and browser automation; use inline UI'],
  ];
  // Scan code, not prose: drop block comments and whole-line // comments first.
  const code = inline.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  const bad = FORBIDDEN.filter(([re]) => re.test(code));
  if (bad.length) bad.forEach(([re, why]) => fail(S, `forbidden API ${re.source}: ${why}`));
  else pass(S, 'no tainted-canvas, fetch/XHR, <audio> or blocking-dialog calls');

  // 4. sprite sheet paths resolve and match their declared grid
  const dir = path.dirname(abs);
  const assetRe = /["'`]((?:\.\.\/)+src\/rocky_pet\/assets\/[^"'`\s)]+?\.png)["'`]/g;
  const seen = new Map();
  for (const a of html.matchAll(assetRe)) {
    const rel = a[1];
    if (seen.has(rel)) continue;
    const lineStart = html.lastIndexOf('\n', a.index) + 1, lineEnd = html.indexOf('\n', a.index);
    const line = html.slice(lineStart, lineEnd < 0 ? undefined : lineEnd);
    seen.set(rel, { line });
  }
  if (!seen.size) fail(S, 'no ../../src/rocky_pet/assets/*.png sprite paths found');
  const sheetNotes = [];
  for (const [rel, { line }] of seen) {
    const p = path.resolve(dir, rel);
    if (!fs.existsSync(p)) { fail(S, `sprite path does not resolve: ${rel} -> ${p}`); continue; }
    const buf = fs.readFileSync(p);
    const w = buf.readUInt32BE(16), hgt = buf.readUInt32BE(20);
    const cols = /\bcols:\s*(\d+)/.exec(line), rows = /\brows:\s*(\d+)/.exec(line);
    if (cols && rows && (w !== +cols[1] * 96 || hgt !== +rows[1] * 96)) {
      fail(S, `${rel} is ${w}x${hgt} but is declared as ${cols[1]}x${rows[1]} tiles of 96 px`);
      continue;
    }
    sheetNotes.push(`${rel.replace(/^(\.\.\/)+src\/rocky_pet\/assets\//, '')} ${w}x${hgt}`);
  }
  if (sheetNotes.length === seen.size) pass(S, `${seen.size} sprite sheet paths resolve and match their grids: ${sheetNotes.join(', ')}`);

  // 5. slug, storage key, review/export hooks
  const slug = /\bslug:\s*['"]([a-z0-9-]+)['"]/.exec(html)?.[1];
  const expectSlug = path.basename(abs).replace(/-interview\.html$/, '');
  if (!slug) fail(S, 'BOARD.slug not found');
  else if (slug !== expectSlug) warn(S, `BOARD.slug "${slug}" differs from file name "${path.basename(abs)}" (expected "${expectSlug}")`);
  else pass(S, `BOARD.slug "${slug}" matches the file name`);
  if (!/rocky-poc:\$\{BOARD\.slug\}|rocky-poc:[a-z0-9-]+:v\d/.test(html)) fail(S, 'localStorage key must be namespaced as rocky-poc:<slug>:v<n>');
  const hooks = ['id="copy-md"', 'id="download-md"', 'id="reset-notes"', 'id="wild-ideas"', 'id="mute"', 'data-verdict-group', 'data-notes', 'window.pocBoard', 'image-rendering: pixelated'];
  const missing = hooks.filter((x) => !html.includes(x));
  if (missing.length) fail(S, `missing required hooks: ${missing.join(', ')}`);
  else pass(S, 'review/export hooks present (copy, download, reset, wild ideas, mute, verdict groups, notes, pocBoard, pixelated)');
}

// ----------------------------------------------------------------- browser ---
function findChrome() {
  const explicit = opt('--chrome') || process.env.CHROME_PATH;
  if (explicit) return explicit;
  for (const name of ['chromium', 'chromium-browser', 'google-chrome', 'google-chrome-stable', 'brave-browser', 'microsoft-edge']) {
    const r = spawnSync(process.platform === 'win32' ? 'where' : 'which', [name], { encoding: 'utf8' });
    if (r.status === 0 && r.stdout.trim()) return r.stdout.trim().split('\n')[0];
  }
  const mac = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
  if (fs.existsSync(mac)) return mac;
  const pw = path.join(os.homedir(), '.cache', 'ms-playwright');
  if (fs.existsSync(pw)) {
    for (const d of fs.readdirSync(pw).filter((x) => x.startsWith('chromium')).sort().reverse()) {
      for (const sub of ['chrome-linux/chrome', 'chrome-linux64/chrome', 'chrome-linux/headless_shell', 'chrome-headless-shell-linux64/chrome-headless-shell']) {
        const p = path.join(pw, d, sub);
        if (fs.existsSync(p)) return p;
      }
    }
  }
  return null;
}

class CDP {
  constructor(url) {
    this.id = 0; this.pending = new Map(); this.handlers = [];
    this.ws = new WebSocket(url);
    this.ready = new Promise((res, rej) => { this.ws.onopen = res; this.ws.onerror = () => rej(new Error('CDP websocket error')); });
    this.ws.onmessage = (ev) => {
      const msg = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString());
      if (msg.id && this.pending.has(msg.id)) {
        const { res, rej } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) rej(new Error(`${msg.error.message}`)); else res(msg.result);
      } else if (msg.method) this.handlers.forEach((h) => h(msg));
    };
  }
  send(method, params = {}, sessionId) {
    const id = ++this.id;
    const p = new Promise((res, rej) => this.pending.set(id, { res, rej }));
    this.ws.send(JSON.stringify(sessionId ? { id, method, params, sessionId } : { id, method, params }));
    return p;
  }
  on(fn) { this.handlers.push(fn); }
}

async function launch(chrome) {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'rocky-poc-profile-'));
  const proc = spawn(chrome, [
    '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
    '--no-first-run', '--no-default-browser-check', '--disable-gpu', '--mute-audio',
    '--autoplay-policy=no-user-gesture-required', '--window-size=1440,1000', 'about:blank',
  ], { stdio: ['ignore', 'ignore', 'pipe'] });
  const wsUrl = await new Promise((res, rej) => {
    let buf = '';
    const to = setTimeout(() => rej(new Error(`browser did not start: ${buf.slice(-400)}`)), 20000);
    proc.stderr.on('data', (d) => {
      buf += d;
      const mm = /DevTools listening on (ws:\/\/\S+)/.exec(buf);
      if (mm) { clearTimeout(to); res(mm[1]); }
    });
    proc.on('exit', (code) => { clearTimeout(to); rej(new Error(`browser exited (${code}): ${buf.slice(-400)}`)); });
  });
  return { proc, profile, wsUrl };
}

function fmtException(d) {
  const ex = d.exception;
  return `${(ex && (ex.description || ex.value)) || d.text} (${d.url || ''}:${d.lineNumber ?? '?'})`.split('\n')[0];
}

async function checkPage(cdp, url, label, { selftestMs, screenshot, mobile, downloadDir, deep }) {
  const S = `runtime ${label}`;
  const { targetId } = await cdp.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  const send = (m, p) => cdp.send(m, p, sessionId);
  const errors = [], requests = new Map(), images = new Set();
  let onLoad = null;
  cdp.on((msg) => {
    if (msg.sessionId !== sessionId) return;
    const p = msg.params || {};
    switch (msg.method) {
      case 'Runtime.exceptionThrown': errors.push(`uncaught exception: ${fmtException(p.exceptionDetails)}`); break;
      case 'Runtime.consoleAPICalled':
        if (p.type === 'error' || p.type === 'assert') errors.push(`console.${p.type}: ${p.args.map((a) => a.value ?? a.description ?? '').join(' ')}`);
        break;
      case 'Log.entryAdded':
        if (p.entry.level === 'error' && !/favicon\.ico/.test(p.entry.url || '')) errors.push(`browser log: ${p.entry.text} ${p.entry.url || ''}`.trim());
        break;
      case 'Network.requestWillBeSent': requests.set(p.requestId, p.request.url); break;
      case 'Network.responseReceived':
        if (p.response.status >= 400 && !/favicon\.ico/.test(p.response.url)) errors.push(`HTTP ${p.response.status} for ${p.response.url}`);
        if (/\.png($|\?)/.test(p.response.url)) images.add(p.response.url);
        break;
      case 'Network.loadingFailed': {
        const u = requests.get(p.requestId) || '?';
        if (!p.canceled && !/favicon\.ico/.test(u)) errors.push(`failed to load ${u}: ${p.errorText}`);
        break;
      }
      case 'Page.loadEventFired': if (onLoad) onLoad(); break;
      default: break;
    }
  });
  await send('Runtime.enable'); await send('Log.enable'); await send('Network.enable'); await send('Page.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  const load = async (fn) => {
    const loaded = new Promise((res, rej) => { onLoad = res; setTimeout(() => rej(new Error('page load timed out')), 20000); });
    await fn();
    await loaded;
    await sleep(1500);
  };
  const evaluate = async (expression, awaitPromise = false) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true });
    if (r.exceptionDetails) throw new Error(fmtException(r.exceptionDetails));
    return r.result.value;
  };

  await load(() => send('Page.navigate', { url }));
  const dom = await evaluate(`(() => {
    const b = window.pocBoard;
    if (!b) return null;
    const cards = [...document.querySelectorAll('[data-card]')];
    return {
      slug: b.slug,
      cards: cards.length,
      verdictGroups: cards.filter((c) => c.querySelectorAll('[data-verdict-group] [data-v]').length === 3).length,
      notes: cards.filter((c) => c.querySelector('textarea[data-notes]')).length,
      stages: cards.filter((c) => c.querySelector('.stage .sprite')).length,
      missingHooks: ['wild-ideas', 'copy-md', 'download-md', 'reset-notes', 'mute'].filter((id) => !document.getElementById(id)),
      pixelated: getComputedStyle(document.querySelector('.sprite')).imageRendering,
      sprites: b.spriteStatus(),
      titles: b.cards().map((c) => c.title),
    };
  })()`);
  if (!dom) { fail(S, 'window.pocBoard is missing (did the runtime boot?)'); }
  else {
    const allOk = dom.cards > 0 && dom.verdictGroups === dom.cards && dom.notes === dom.cards && dom.stages === dom.cards && !dom.missingHooks.length;
    (allOk ? pass : fail)(S, `${dom.cards} cards: ${dom.verdictGroups} verdict groups (Love/Tweak/Skip), ${dom.notes} thoughts textareas, ${dom.stages} live stages with sprites${dom.missingHooks.length ? `; missing ${dom.missingHooks.join(', ')}` : ''}`);
    (dom.pixelated === 'pixelated' ? pass : fail)(S, `sprites render with image-rendering: ${dom.pixelated}`);
    const sheets = Object.entries(dom.sprites);
    const badSheets = sheets.filter(([, s]) => !s.ok);
    if (!sheets.length) fail(S, 'no sprite sheets reported by pocBoard.spriteStatus()');
    else if (badSheets.length) fail(S, `sprite sheets failed: ${badSheets.map(([k, s]) => `${k} (${s.error || `${s.width}x${s.height}, expected ${s.expected}`})`).join(', ')}`);
    else pass(S, `${sheets.length} sprite sheets loaded at their expected size: ${sheets.map(([k, s]) => `${k} ${s.width}x${s.height}`).join(', ')}`);
  }
  if (!deep || !dom) { await cdp.send('Target.closeTarget', { targetId }); return errors; }

  const st = await evaluate(`window.pocBoard.selfTest(${selftestMs})`, true);
  const stBad = Object.entries(st).filter(([, v]) => v !== 'ok');
  (stBad.length ? fail : pass)(S, `card demos ran for ${selftestMs} ms: ${Object.entries(st).map(([k, v]) => `${k} ${v}`).join(', ')}`);

  // persistence across reload
  const probe = 'check-board persistence probe';
  const first = await evaluate(`(() => {
    const c = document.querySelector('[data-card]');
    c.querySelector('[data-v="love"]').click();
    const t = c.querySelector('textarea[data-notes]');
    t.value = ${JSON.stringify(probe)}; t.dispatchEvent(new Event('input', { bubbles: true }));
    const w = document.getElementById('wild-ideas');
    w.value = 'probe idea'; w.dispatchEvent(new Event('input', { bubbles: true }));
    return c.dataset.card;
  })()`);
  await sleep(800);
  await load(() => send('Page.reload', {}));
  const after = await evaluate(`(() => {
    const c = document.querySelector('[data-card="${first}"]');
    return { verdict: c.dataset.verdict, pressed: c.querySelector('[data-v="love"]').getAttribute('aria-pressed'), notes: c.querySelector('textarea[data-notes]').value, ideas: document.getElementById('wild-ideas').value, md: window.pocBoard.toMarkdown() };
  })()`);
  const persisted = after.verdict === 'love' && after.pressed === 'true' && after.notes === probe && after.ideas === 'probe idea';
  (persisted ? pass : fail)(S, `verdict, thoughts and wild ideas survive a reload (localStorage): ${persisted ? 'yes' : JSON.stringify(after).slice(0, 200)}`);
  const mdOk = after.md.startsWith('# Rocky POC interview') && after.md.includes(probe) && after.md.includes('Love it') && dom.titles.every((t) => after.md.includes(t)) && after.md.includes('probe idea');
  (mdOk ? pass : fail)(S, `Markdown export has the header, every option title, the verdict, the thoughts and wild ideas (${after.md.length} chars)`);

  // copy button: clipboard or the fallback dialog
  await evaluate(`document.getElementById('copy-md').click()`);
  await sleep(600);
  const copy = await evaluate(`({ dialog: document.getElementById('copy-dialog').open, fallback: document.getElementById('copy-fallback').value.length, button: document.getElementById('copy-md').textContent, toast: [...document.querySelectorAll('.toast')].map((t) => t.textContent).join(' | ') })`);
  if (copy.dialog) { pass(S, `copy button: clipboard unavailable headless, fallback dialog opened with ${copy.fallback} chars of Markdown`); await evaluate(`document.getElementById('copy-dialog').close()`); }
  else if (copy.button === 'Copied!') pass(S, `copy button: copied to clipboard ("${copy.button}", toast "${copy.toast}")`);
  else fail(S, `copy button gave no confirmation and no fallback: ${JSON.stringify(copy)}`);

  // download button
  if (downloadDir) {
    await cdp.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: downloadDir, eventsEnabled: true });
    await evaluate(`document.getElementById('download-md').click()`);
    let got = null;
    for (let i = 0; i < 40 && !got; i++) {
      await sleep(150);
      got = fs.readdirSync(downloadDir).find((f) => f.endsWith('.md'));
    }
    if (got) {
      const text = fs.readFileSync(path.join(downloadDir, got), 'utf8');
      (text.includes(probe) ? pass : fail)(S, `download button saved ${got} (${text.length} bytes)`);
    } else fail(S, 'download button produced no .md file');
  }

  await evaluate(`localStorage.removeItem(${JSON.stringify(`rocky-poc:${dom.slug}:v1`)})`);

  const shoot = async (out, width, mob) => {
    await send('Emulation.setDeviceMetricsOverride', { width, height: 1000, deviceScaleFactor: 1, mobile: mob });
    await sleep(600);
    const metrics = await send('Page.getLayoutMetrics');
    const height = Math.ceil((metrics.cssContentSize || metrics.contentSize).height);
    await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: mob });
    await sleep(1800);
    const { data } = await send('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(out, Buffer.from(data, 'base64'));
    pass(S, `screenshot ${width}x${height} -> ${out}`);
  };
  if (screenshot) await shoot(screenshot, 1440, false);
  if (mobile) await shoot(mobile, 390, true);
  await cdp.send('Target.closeTarget', { targetId });
  return errors;
}

function serve(root) {
  const types = { '.html': 'text/html; charset=utf-8', '.png': 'image/png', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.md': 'text/markdown' };
  const server = http.createServer((req, res) => {
    const u = decodeURIComponent(new URL(req.url, 'http://x').pathname);
    const p = path.join(root, path.normalize(u).replace(/^([/\\])+/, ''));
    if (!p.startsWith(root) || !fs.existsSync(p) || fs.statSync(p).isDirectory()) { res.writeHead(404); res.end('not found'); return; }
    res.writeHead(200, { 'content-type': types[path.extname(p)] || 'application/octet-stream' });
    fs.createReadStream(p).pipe(res);
  });
  return new Promise((res) => server.listen(0, '127.0.0.1', () => res(server)));
}

function repoRoot(start) {
  let d = path.dirname(start);
  while (d !== path.dirname(d)) {
    if (fs.existsSync(path.join(d, 'src', 'rocky_pet', 'assets'))) return d;
    d = path.dirname(d);
  }
  return process.cwd();
}

async function browserChecks() {
  const chrome = findChrome();
  if (!chrome) { fail('runtime', 'no Chromium/Chrome found: install one, pass --chrome <path>, or run with --static-only'); return; }
  let b;
  try { b = await launch(chrome); } catch (e) { fail('runtime', e.message); return; }
  const downloadDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rocky-poc-dl-'));
  let server = null;
  try {
    const cdp = new CDP(b.wsUrl);
    await cdp.ready;
    const selftestMs = Number(opt('--selftest-ms', 9000));
    const fileUrl = new URL(`file://${abs.split(path.sep).join('/')}`).href;
    const fileErrors = await checkPage(cdp, fileUrl, '(file://)', { selftestMs, screenshot: opt('--screenshot'), mobile: opt('--mobile'), downloadDir, deep: true });
    (fileErrors.length ? fail : pass)('runtime (file://)', fileErrors.length ? `${fileErrors.length} errors:\n      ${fileErrors.join('\n      ')}` : '0 uncaught exceptions, 0 console errors, 0 failed resource loads');
    if (!flag('--no-http')) {
      const root = repoRoot(abs);
      server = await serve(root);
      const rel = path.relative(root, abs).split(path.sep).join('/');
      const httpUrl = `http://127.0.0.1:${server.address().port}/${rel}`;
      const httpErrors = await checkPage(cdp, httpUrl, '(http://)', { selftestMs: Math.min(selftestMs, 4000), deep: true });
      (httpErrors.length ? fail : pass)('runtime (http://)', httpErrors.length ? `${httpErrors.length} errors:\n      ${httpErrors.join('\n      ')}` : `0 uncaught exceptions, 0 console errors, 0 failed resource loads at ${httpUrl}`);
    }
    cdp.ws.close();
  } catch (e) {
    fail('runtime', `browser run aborted: ${e.message}`);
  } finally {
    if (server) server.close();
    b.proc.kill('SIGKILL');
    await sleep(300);
    fs.rmSync(b.profile, { recursive: true, force: true });
    fs.rmSync(downloadDir, { recursive: true, force: true });
  }
}

staticChecks();
if (!flag('--static-only')) await browserChecks();

console.log(`rocky-poc-interview board check: ${path.relative(process.cwd(), abs)}`);
let section = '';
for (const r of results) {
  if (r.section !== section) { section = r.section; console.log(`\n${section}`); }
  console.log(`  ${r.ok ? (r.warn ? 'WARN' : 'PASS') : 'FAIL'}  ${r.msg}`);
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\nRESULT: ${failed ? `FAIL (${failed} failing check${failed > 1 ? 's' : ''})` : 'PASS'}`);
process.exit(failed ? 1 : 0);
