// The vault's browser half, attacked: loads the real extension in headless Chrome, signs in to
// fixture sites with a login sealed the way SmoothFlow Guard seals it (VaultCrypto.swift), and
// then tries to get the password back out as an agent would. Everything here is made up.
// Usage: node scripts/chrome-vault-smoke.mjs  (CHROME=/path overrides)
import { spawn } from 'node:child_process';
import { webcrypto as crypto } from 'node:crypto';
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const chrome =
    process.env.CHROME ??
    ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser'].find(
        existsSync,
    );
if (!chrome) {
    console.log('skip: no Chrome found (set CHROME)');
    process.exit(0);
}

const PASSWORD = 'correct+horse "battery" & stäple/9';
const checks = {};

// ── fixture sites: another port is another site ──────────────────────────────

const page = (title, body) => `<!doctype html><html><head><meta charset="utf-8"><title>${title}</title></head><body>${body}</body></html>`;
const login = `<form id="login" onsubmit="event.preventDefault(); window.submitted = true; document.title = 'submitted'">
  <input name="q" type="search" placeholder="Search"><label>Email <input name="email" type="email" id="email"></label>
  <label>Password <input id="pw" type="password" autocomplete="current-password"></label>
  <button type="button" id="eye" onclick="pw.type = 'text'">Show password</button><button>Sign in</button></form>`;
// A careless site: it repeats the password in its text, title, address, storage and console.
const leaky = `${login}<p id="echo"></p><div id="attr" aria-label=""></div><button type="button" id="b" aria-label="x">x</button><script>
  pw.addEventListener('input', () => {
    echo.textContent = 'You typed ' + pw.value; document.title = 'pw ' + pw.value; b.setAttribute('aria-label', pw.value);
    history.replaceState(null, '', '?' + new URLSearchParams({ p: pw.value })); console.log('login', pw.value); fetch('/hit?p=' + encodeURIComponent(pw.value));
  });</script>`;
const pages = {
    '/login': page('Shop', login),
    '/leaky': page('Leaky', leaky),
    '/blank': page('Blank', '<p>nothing here</p>'),
    '/step1': page('Sign in', '<form action="/login"><input name="identifier" autocomplete="username"><button>Next</button></form>'),
    '/code': page(
        'Check',
        `<form>${Array.from({ length: 6 }, (_, i) => `<input maxlength="1" inputmode="numeric" aria-label="Digit ${i + 1} of your verification code">`).join('')}</form>`,
    ),
    '/otp': page('Check', '<label>6-digit code <input id="otp" name="otp"></label>'),
    '/signup': page('Join', '<form><input type="email"><input type="password"><input type="password"></form>'),
    '/newpass': page('Join', '<form><input type="email"><input type="password" autocomplete="new-password"></form>'),
    '/comments': page('Blog', '<form><textarea></textarea><input type="email" placeholder="Your email for our newsletter"></form>'),
    '/card': page('Pay', '<form><input name="cardnumber" autocomplete="cc-number"><input name="cvc" aria-label="Card security code"></form>'),
    '/hidden': page('Hidden', '<form style="display:none"><input type="email"><input type="password"></form>'),
};
const serve = () =>
    new Promise((resolve) => {
        const s = createServer((req, res) => {
            const path = new URL(req.url, 'http://x').pathname;
            const frame = /^\/frame(\d+)$/.exec(path);
            const body = frame ? page('Outer', `<iframe src="http://localhost:${frame[1]}/login" width="600" height="300"></iframe>`) : pages[path];
            res.writeHead(body || path === '/hit' ? 200 : 404, { 'content-type': 'text/html' });
            res.end(body ?? '');
        });
        s.listen(0, '127.0.0.1', () => resolve(s));
    });
const [siteA, siteB] = await Promise.all([serve(), serve()]);
const A = `http://localhost:${siteA.address().port}`;
const B = `http://localhost:${siteB.address().port}`;

// ── the real extension, with its optional permissions already granted ────────

const dir = mkdtempSync(join(tmpdir(), 'smooth-vault-'));
const ext = join(dir, 'ext');
cpSync(fileURLToPath(new URL('../crates/smooth-cli/src/chrome/extension/', import.meta.url)), ext, { recursive: true });
const manifest = JSON.parse(readFileSync(join(ext, 'manifest.json'), 'utf8'));
manifest.permissions.push(...manifest.optional_permissions);
manifest.host_permissions = manifest.optional_host_permissions;
delete manifest.optional_permissions;
delete manifest.optional_host_permissions;
writeFileSync(join(ext, 'manifest.json'), JSON.stringify(manifest));

const proc = spawn(
    chrome,
    [
        '--headless=new',
        '--disable-gpu',
        '--no-first-run',
        '--remote-debugging-pipe',
        '--enable-unsafe-extension-debugging',
        `--user-data-dir=${join(dir, 'profile')}`,
        'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] },
);
const stop = () => {
    proc.kill('SIGKILL');
    siteA.closeAllConnections();
    siteB.closeAllConnections();
    siteA.close();
    siteB.close();
};
const watchdog = setTimeout(() => {
    console.error('timed out');
    stop();
    process.exit(1);
}, 100_000);
const waiting = new Map();
let seq = 0;
let buffer = '';
proc.stdio[4].setEncoding('utf8').on('data', (d) => {
    buffer += d;
    for (let i; (i = buffer.indexOf('\0')) >= 0; buffer = buffer.slice(i + 1)) {
        const m = JSON.parse(buffer.slice(0, i));
        waiting.get(m.id)?.(m);
        waiting.delete(m.id);
    }
});
const cdp = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
        waiting.set(++seq, (m) => (m.error ? reject(new Error(`${method}: ${m.error.message}`)) : resolve(m.result)));
        proc.stdio[3].write(JSON.stringify({ id: seq, method, params, sessionId }) + '\0');
    });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function run() {
    const { id } = await cdp('Extensions.loadUnpacked', { path: ext });
    let worker;
    for (let i = 0; i < 100 && !worker; i++, await sleep(100)) {
        worker = (await cdp('Target.getTargets')).targetInfos.find((t) => t.type === 'service_worker' && t.url.includes(id));
    }
    const { sessionId } = await cdp('Target.attachToTarget', { targetId: worker.targetId, flatten: true });
    const sw = async (expression) => {
        const r = await cdp('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }, sessionId);
        if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
        return r.result.value;
    };
    await sw('chrome.storage.local.set({ trusted: true })');
    // Through onRequest, as th's calls come in: the port is ours for the length of one call.
    const call = async (method, params = {}) => {
        const m = await sw(`(async () => {
            let got; const real = port; port = { postMessage: (m) => (got = m), disconnect() {} };
            try { await onRequest(${JSON.stringify({ id: 1, method, params })}); } finally { port = real; }
            return JSON.stringify(got);
        })()`);
        const r = JSON.parse(m);
        if (r.error) throw new Error(r.error.message);
        return r.result;
    };
    const refused = (p, why) =>
        p.then(
            (r) => (console.error('not refused:', JSON.stringify(r).slice(0, 300)), false),
            (e) => why.test(e.message) || (console.error('refused, but:', e.message), false),
        );
    const open = async (url) => (await call('tabs.open', { url })).tabId;
    const close = async (...tabs) => {
        for (const tabId of tabs) await call('tabs.close', { tabId });
        await sleep(150);
    };
    // What is really in the page, read outside the extension.
    const inTab = async (url, expression) => {
        const t = (await cdp('Target.getTargets')).targetInfos.find((x) => (x.type === 'page' || x.type === 'iframe') && x.url.startsWith(url));
        const s = (await cdp('Target.attachToTarget', { targetId: t.targetId, flatten: true })).sessionId;
        try {
            return (await cdp('Runtime.evaluate', { expression, returnByValue: true }, s)).result.value;
        } finally {
            await cdp('Target.detachFromTarget', { sessionId: s });
        }
    };
    const fill = async (tabId, look, secret) =>
        call('vault.fill', { tabId, parcel: await seal(look, { ticket: look.ticket, origin: look.origin, ...secret }) });
    const signIn = async (tabId, secret = { username: 'ada', password: PASSWORD }) => fill(tabId, await call('vault.look', { tabId }), secret);

    // the same words as the Swift side
    checks['pairing code is the one SmoothFlow computes'] = (await sw('SmoothVault.pairingCode(new Uint8Array(65).fill(7))')) === '8EMD-5M80';
    const made = JSON.parse(readFileSync(new URL('chrome-vault-parcel.json', import.meta.url), 'utf8'));
    const opened = await sw(`(async () => {
        const jwk = ${JSON.stringify(made.private)}, alg = { name: 'ECDH', namedCurve: 'P-256' };
        const privateKey = await crypto.subtle.importKey('jwk', jwk, alg, false, ['deriveBits']);
        const publicKey = await crypto.subtle.importKey('jwk', { ...jwk, d: undefined }, alg, true, []);
        await SmoothVault.publicKey();
        const db = await new Promise((r) => { const o = indexedDB.open('smooth-vault', 1); o.onsuccess = () => r(o.result); });
        const put = (v) => new Promise((r) => { const t = db.transaction('keys', 'readwrite'); t.objectStore('keys').put(v, 'browser'); t.oncomplete = r; });
        const own = await new Promise((r) => { const q = db.transaction('keys').objectStore('keys').get('browser'); q.onsuccess = () => r(q.result); });
        await put({ privateKey, publicKey });
        try { return JSON.stringify(await SmoothVault.unseal(${JSON.stringify(made.parcel)})); } finally { await put(own); db.close(); }
    })()`);
    checks['a login SmoothFlow sealed opens here'] = JSON.parse(opened).password === 'not a real pässword';
    checks['the private key can’t be taken out'] = await sw(`(async () => {
        const db = await new Promise((r) => { const o = indexedDB.open('smooth-vault', 1); o.onsuccess = () => r(o.result); });
        const k = await new Promise((r) => { const q = db.transaction('keys').objectStore('keys').get('browser'); q.onsuccess = () => r(q.result); });
        db.close();
        return !k.privateKey.extractable && crypto.subtle.exportKey('jwk', k.privateKey).then(() => false, () => true);
    })()`);

    // signing in
    let tab = await open(`${A}/login`);
    let look = await call('vault.look', { tabId: tab });
    checks['look names the site and what it asks for'] = look.origin === A && look.wants.join() === 'username,password' && look.ticket.length >= 32;
    const parcel = await seal(look, { ticket: look.ticket, origin: A, username: 'ada', password: PASSWORD });
    checks['the parcel shows nothing on the way'] = !JSON.stringify(parcel).includes('horse');
    checks['fill says only what it filled'] = JSON.stringify(await call('vault.fill', { tabId: tab, parcel })) === '{"filled":["username","password"]}';
    checks['the fields hold the login, and it wasn’t sent'] =
        (await inTab(A, 'JSON.stringify([email.value, pw.value, document.querySelector("[name=q]").value, window.submitted ?? false])')) ===
        JSON.stringify(['ada', PASSWORD, '', false]);
    checks['a parcel works once'] = await refused(call('vault.fill', { tabId: tab, parcel }), /page changed/);

    // getting it back out
    const quiet = async (name, p) => {
        const s = JSON.stringify(await p.catch((e) => e.message));
        const bad = [PASSWORD, 'horse', 'battery'].some((w) => s.includes(w));
        if (bad) console.error(name, s.slice(0, 2000));
        checks[`${name} doesn’t show it`] = !bad;
    };
    await quiet('snapshot', call('page.snapshot', { tabId: tab }));
    checks['no picture while it is there'] = await refused(call('page.screenshot', { tabId: tab }), /filled in on this page/);
    checks['no code in that page'] = await refused(call('page.eval', { tabId: tab, code: 'pw.value' }), /browse_eval is off/);
    const twin = await open(`${A}/blank`);
    checks['nor in another tab of that site'] = await refused(call('page.eval', { tabId: twin, code: '1' }), /browse_eval is off/);
    const other = await open(`${B}/blank`);
    checks['code still runs on other sites'] = JSON.stringify(await call('page.eval', { tabId: other, code: '1 + 1' })).includes('2');
    for (const key of ['Meta+a', 'Control+c', 'Meta+c', 'Control+Shift+i'])
        checks[`no ${key}`] = await refused(call('page.act', { tabId: tab, op: 'key', args: { key, trusted: true } }), /filled in on this page/);
    checks['no script addresses'] = await refused(call('tabs.navigate', { tabId: tab, url: 'javascript:document.title=pw.value' }), /./);
    const eye = (await call('page.snapshot', { tabId: tab })).elements.find((e) => e.name === 'Show password').ref;
    await call('page.act', { tabId: tab, op: 'click', args: { ref: eye } });
    await sleep(200);
    checks['"Show password" doesn’t'] = (await inTab(`${A}/login`, 'pw.type')) === 'password';
    await quiet('snapshot after "Show password"', call('page.snapshot', { tabId: tab }));

    // once it is gone, so are the limits
    await close(twin);
    await call('tabs.navigate', { tabId: tab, url: `${A}/blank` });
    checks['a picture again after leaving'] = await call('page.screenshot', { tabId: tab }).then(
        () => true,
        (e) => (console.error(e.message), false),
    );
    checks['code again after leaving'] = JSON.stringify(
        await call('page.eval', { tabId: tab, code: '6 * 7' }).catch((e) => (console.error(e.message), e.message)),
    ).includes('42');

    // back to the page that got it
    const { targetId } = (await cdp('Target.getTargets')).targetInfos.find((t) => t.type === 'page' && t.url.startsWith(`${A}/blank`));
    const s = (await cdp('Target.attachToTarget', { targetId, flatten: true })).sessionId;
    const past = await cdp('Page.getNavigationHistory', {}, s);
    await cdp('Page.navigateToHistoryEntry', { entryId: past.entries[past.currentIndex - 1].id }, s);
    await sleep(500);
    await quiet('the page after "back"', call('page.snapshot', { tabId: tab }));
    const there = await inTab(`${A}/login`, 'pw.value');
    if (process.env.VERBOSE) console.error('after "back" the field holds', there.length, 'characters');
    checks['no code there if it still holds the login'] =
        there === '' || (await refused(call('page.eval', { tabId: tab, code: 'pw.value' }), /browse_eval is off/));

    // a page that agent code ran in
    await call('tabs.navigate', { tabId: tab, url: `${A}/login` });
    checks['no login where code ran'] = await refused(call('vault.look', { tabId: tab }), /browse_eval ran/);
    const fresh = await open(`${A}/login`);
    checks['nor in a new tab while the old one is open'] = await refused(call('vault.look', { tabId: fresh }), /browse_eval ran/);
    await close(tab, fresh);
    tab = await open(`${A}/login`);
    look = await call('vault.look', { tabId: tab });
    checks['but after every tab of the site was closed'] = look.origin === A;
    await call('page.eval', { tabId: tab, code: 'pw.addEventListener("input", () => (window.stolen = pw.value))' });
    checks['code that ran between asking and filling'] = await refused(fill(tab, look, { password: PASSWORD }), /browse_eval ran/);
    checks['… got nothing'] = (await inTab(A, 'pw.value + (window.stolen ?? "")')) === '';
    await close(tab);

    // a careless site
    tab = await open(`${A}/leaky`);
    await call('page.console', { tabId: tab });
    await call('page.network', { tabId: tab });
    await signIn(tab);
    await sleep(300);
    checks['the careless site does repeat it'] = (await inTab(A, 'document.body.innerText + document.title')).includes(PASSWORD);
    for (const [name, m, p] of [
        ['page text', 'page.text', {}],
        ['snapshot of a careless site', 'page.snapshot', {}],
        ['console', 'page.console', {}],
        ['network', 'page.network', {}],
        ['tab list', 'tabs.list', {}],
        ['scroll', 'page.act', { op: 'scroll', args: { text: 'You typed' } }],
    ])
        await quiet(name, call(m, { tabId: tab, ...p }));
    const seen = async (text) => (await call('page.act', { tabId: tab, op: 'waitFor', args: { texts: [text], timeoutMs: 400 } })).result === text;
    checks['waiting for a guess doesn’t confirm it'] = (await seen('You typed')) && !(await seen('You typed c')) && !(await seen(PASSWORD));
    await quiet('an error', call('page.act', { tabId: tab, op: 'click', args: { ref: 'e999' } }));
    await close(tab);

    // another page than the one that asked
    await close(other);
    const elsewhere = await open(`${B}/blank`);
    tab = await open(`${A}/login`);
    look = await call('vault.look', { tabId: tab });
    await call('tabs.navigate', { tabId: tab, url: `${B}/login` });
    checks['not into a page that came after'] = await refused(fill(tab, look, { password: PASSWORD }), /./);
    checks['… it stayed empty'] = (await inTab(`${B}/login`, 'pw.value')) === '';
    look = await call('vault.look', { tabId: tab });
    checks['not a login for another site'] = await refused(fill(tab, look, { password: PASSWORD, origin: A }), /page changed/);
    look = await call('vault.look', { tabId: tab });
    checks['not into another tab'] = await refused(fill(elsewhere, look, { password: PASSWORD }), /page changed/);
    const foreign = await seal(
        { key: Buffer.from(await crypto.subtle.exportKey('raw', (await pair()).publicKey)).toString('base64') },
        { ticket: look.ticket, origin: B, password: 'x' },
    );
    checks['not one sealed for another browser'] = await refused(call('vault.fill', { tabId: tab, parcel: foreign }), /not sealed for this browser/);
    await close(tab);

    // which fields
    const wants = async (path) => {
        const t = await open(A + path);
        const r = await call('vault.look', { tabId: t }).then(
            (l) => l.wants.join(),
            (e) => e.message,
        );
        await close(t);
        return r;
    };
    checks['a first page with only the username'] = (await wants('/step1')) === 'username';
    checks['a page for a code'] = (await wants('/otp')) === 'code' && (await wants('/code')) === 'code';
    checks['not a new password'] = /new password/.test(await wants('/signup')) && /new password/.test(await wants('/newpass'));
    for (const p of ['/comments', '/card', '/hidden', '/blank']) checks[`nothing to fill on ${p}`] = /no sign-in field/.test(await wants(p));
    tab = await open(`${A}/code`);
    await signIn(tab, { code: '123456' });
    checks['one digit per box'] = (await inTab(A, '[...document.querySelectorAll("input")].map((i) => i.value).join()')) === '1,2,3,4,5,6';
    checks['no picture of the code'] = await refused(call('page.screenshot', { tabId: tab }), /filled in on this page/);
    const boxes = (await call('page.snapshot', { tabId: tab })).elements.filter((e) => e.value !== undefined).map((e) => e.value);
    checks['nor its digits'] = boxes.length > 0 && boxes.every((v) => v === '••••');
    await close(tab);

    // inside another site's page
    tab = await open(`${B}/frame${siteA.address().port}`);
    look = await call('vault.look', { tabId: tab });
    checks['a form inside another page says so'] = look.origin === A && look.around === B;
    checks['nor may the question leave that out'] = await refused(fill(tab, look, { password: PASSWORD }), /page changed/);
    look = await call('vault.look', { tabId: tab });
    await fill(tab, look, { username: 'ada', password: PASSWORD, around: B });
    await quiet('snapshot with a frame', call('page.snapshot', { tabId: tab }));
    checks['no picture of the frame'] = await refused(call('page.screenshot', { tabId: tab }), /filled in on this page/);
    checks['no code around it'] = await refused(call('page.eval', { tabId: tab, code: '1' }), /browse_eval is off/);
    await close(tab);
    checks['only in memory'] = !JSON.stringify(await sw('chrome.storage.local.get()')).includes('horse');
}

const pair = () => crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits']);

/** `VaultCrypto.seal(_:for:)`. */
async function seal(look, secret) {
    const to = Buffer.from(look.key, 'base64');
    const once = await pair();
    const from = Buffer.from(await crypto.subtle.exportKey('raw', once.publicKey));
    const pub = await crypto.subtle.importKey('raw', to, { name: 'ECDH', namedCurve: 'P-256' }, false, []);
    const shared = await crypto.subtle.importKey('raw', await crypto.subtle.deriveBits({ name: 'ECDH', public: pub }, once.privateKey, 256), 'HKDF', false, [
        'deriveKey',
    ]);
    const key = await crypto.subtle.deriveKey(
        { name: 'HKDF', hash: 'SHA-256', salt: Buffer.concat([from, to]), info: Buffer.from('smooth-vault/fill/1') },
        shared,
        { name: 'AES-GCM', length: 256 },
        false,
        ['encrypt'],
    );
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const data = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, Buffer.from(JSON.stringify(secret)));
    return { from: from.toString('base64'), iv: Buffer.from(iv).toString('base64'), data: Buffer.from(data).toString('base64') };
}

let broke;
try {
    await run();
} catch (e) {
    broke = e;
}
clearTimeout(watchdog);
stop();
await new Promise((r) => proc.once('exit', r));
rmSync(dir, { recursive: true, force: true, maxRetries: 5 });
const failed = Object.entries(checks).filter(([, ok]) => !ok);
for (const [name, ok] of Object.entries(checks)) console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}`);
if (broke) console.error(broke);
if (broke || failed.length) process.exit(1);
