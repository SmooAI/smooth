// The browser's half of the vault (ADR-020). SmoothFlow Guard seals a login for this
// extension's own key; only here is it opened, and only into the page it was asked for.
//
// After that the page is sealed: agents can't run code in it, take its picture while the
// password is there, or read the values back out of any answer. And a page an agent ran
// code in gets nothing, because that code could be waiting for the password.
//
// No chrome.* calls outside `storage`, so scripts/chrome-vault-smoke.mjs can run it.
const SmoothVault = (() => {
    const TICKET_MS = 3 * 60 * 1000;
    const text = new TextEncoder();
    const b64 = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf)));
    const unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

    // ── this browser's key ─────────────────────────────────────────────────────
    // Made here, and not exportable: nothing outside can ask for its private half.

    function db(mode, use) {
        return new Promise((resolve, reject) => {
            const open = indexedDB.open('smooth-vault', 1);
            open.onupgradeneeded = () => open.result.createObjectStore('keys');
            open.onerror = () => reject(open.error);
            open.onsuccess = () => {
                const tx = open.result.transaction('keys', mode);
                const req = use(tx.objectStore('keys'));
                tx.oncomplete = () => (open.result.close(), resolve(req.result));
                tx.onerror = tx.onabort = () => (open.result.close(), reject(tx.error));
            };
        });
    }

    async function pair() {
        const found = await db('readonly', (s) => s.get('browser'));
        if (found) return found;
        const made = await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, false, ['deriveBits']);
        // `add` fails if the popup or the worker was faster: then theirs is the one.
        await db('readwrite', (s) => s.add(made, 'browser')).catch(() => {});
        return db('readonly', (s) => s.get('browser'));
    }

    const publicKey = async () => new Uint8Array(await crypto.subtle.exportKey('raw', (await pair()).publicKey));

    /** What the person types in SmoothFlow to connect this browser: `VaultCrypto.pairingCode`. */
    async function pairingCode(raw) {
        const base = await crypto.subtle.importKey('raw', raw, 'PBKDF2', false, ['deriveBits']);
        const params = { name: 'PBKDF2', hash: 'SHA-256', salt: text.encode('smooth-vault/pair/1'), iterations: 300000 };
        const bits = new Uint8Array(await crypto.subtle.deriveBits(params, base, 64));
        const c = [...bits].map((b) => '0123456789ABCDEFGHJKMNPQRSTVWXYZ'[b & 31]).join('');
        return `${c.slice(0, 4)}-${c.slice(4)}`;
    }

    /** Opens what `VaultCrypto.seal(_:for:)` made. */
    async function unseal(parcel) {
        const { privateKey, publicKey: pub } = await pair();
        const mine = new Uint8Array(await crypto.subtle.exportKey('raw', pub));
        const from = unb64(parcel.from);
        const theirs = await crypto.subtle.importKey('raw', from, { name: 'ECDH', namedCurve: 'P-256' }, false, []);
        const shared = await crypto.subtle.importKey('raw', await crypto.subtle.deriveBits({ name: 'ECDH', public: theirs }, privateKey, 256), 'HKDF', false, [
            'deriveKey',
        ]);
        const salt = new Uint8Array([...from, ...mine]);
        const key = await crypto.subtle.deriveKey(
            { name: 'HKDF', hash: 'SHA-256', salt, info: text.encode('smooth-vault/fill/1') },
            shared,
            { name: 'AES-GCM', length: 256 },
            false,
            ['decrypt'],
        );
        const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: unb64(parcel.iv) }, key, unb64(parcel.data)).catch(() => {
            throw new Error('that login was not sealed for this browser: try browse_vault_fill again');
        });
        return JSON.parse(new TextDecoder().decode(plain));
    }

    // ── which pages are sealed, and which are spoiled ──────────────────────────

    /**
     * `store` is chrome.storage.session: in memory only, not on disk, gone with the browser,
     * and it survives the worker being stopped.
     */
    function guard(store) {
        const s = { sealed: [], values: {}, spoiled: [] };
        const ready = store.get('vault').then((got) => {
            const v = got.vault ?? {};
            s.sealed.push(...(v.sealed ?? []));
            s.spoiled.push(...(v.spoiled ?? []));
            for (const [tab, list] of Object.entries(v.values ?? {})) s.values[tab] = [...(s.values[tab] ?? []), ...list];
        });
        const save = () => ready.then(() => store.set({ vault: s }));
        const tickets = new Map();

        const originOf = (url) => {
            try {
                return new URL(url).origin;
            } catch {
                return 'null';
            }
        };

        return {
            ready,

            /** The page `look` saw: its parcel is good for this document only, once, and not for long. */
            ticket(page) {
                const id = [...crypto.getRandomValues(new Uint8Array(24))].map((b) => b.toString(16).padStart(2, '0')).join('');
                for (const [k, t] of tickets) if (t.until < Date.now()) tickets.delete(k);
                tickets.set(id, { ...page, until: Date.now() + TICKET_MS });
                return id;
            },
            redeem(tabId, secret) {
                const t = tickets.get(secret.ticket);
                tickets.delete(secret.ticket);
                const around = t?.around === t?.origin ? undefined : t?.around;
                if (!t || t.until < Date.now() || t.tabId !== tabId || t.origin !== secret.origin || around !== secret.around) {
                    throw new Error('the page changed since the login was asked for: try browse_vault_fill again');
                }
                return t;
            },

            /** Before the values are written. */
            async seal(tabId, values) {
                if (!s.sealed.includes(tabId)) s.sealed.push(tabId);
                const list = (s.values[tabId] ??= []);
                for (const v of values) if (v && !list.includes(v)) list.push(v);
                await save();
            },
            /** Tabs that got a login since they were opened: a page that was left can come back with "back". */
            sealedTabs: () => [...s.sealed],

            /** Before an agent's code runs in a tab. The code can reach every page of its own site, and what opened it. */
            async spoil(tab, opener) {
                const own = originOf(tab.url);
                for (const o of own === 'null' && opener ? [originOf(opener.url)] : [own]) if (o !== 'null' && !s.spoiled.includes(o)) s.spoiled.push(o);
                await save();
            },
            isSpoiled: (origin) => s.spoiled.includes(origin),

            /** Code dies with its pages: a site is clean again when no tab shows it. */
            async tabsChanged(tabs) {
                await ready;
                const open = new Set(tabs.flatMap((t) => [originOf(t.url), originOf(t.pendingUrl)]));
                // A tab without an address of its own may be a popup of any site.
                const popup = tabs.some((t) => t.openerTabId !== undefined && originOf(t.url) === 'null');
                const spoiled = s.spoiled.filter((o) => popup || open.has(o));
                const ids = new Set(tabs.map((t) => String(t.id)));
                const gone = Object.keys(s.values).filter((id) => !ids.has(id));
                if (spoiled.length === s.spoiled.length && !gone.length) return;
                s.spoiled = spoiled;
                for (const id of gone) delete s.values[id];
                s.sealed = s.sealed.filter((id) => ids.has(String(id)));
                await save();
            },

            /** Any answer to an agent, with what was filled in blotted out. */
            hide: (answer) => blot(answer, Object.values(s.values).flat()),
        };
    }

    /** Every string in `x`, without `values`, also as they look inside an address or JSON. */
    function blot(x, values) {
        const long = values.filter((v) => v.length >= 4);
        if (!long.length) return x;
        const forms = [
            ...new Set(long.flatMap((v) => [v, encodeURIComponent(v), new URLSearchParams([['', v]]).toString().slice(1), JSON.stringify(v).slice(1, -1)])),
        ];
        forms.sort((a, b) => b.length - a.length);
        const walk = (v, key) => {
            if (typeof v === 'string') return key === 'dataUrl' ? v : forms.reduce((s, f) => s.replaceAll(f, '••••'), v);
            if (Array.isArray(v)) return v.map((e) => walk(e));
            if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, e]) => [k, walk(e, k)]));
            return v;
        };
        return walk(x);
    }

    return { publicKey, pairingCode, unseal, guard, blot, b64 };
})();

if (typeof module !== 'undefined') module.exports = SmoothVault;
