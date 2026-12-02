// Scriptlets: small defences run in a page before its own scripts, for the filter lists' `##+js(...)`
// rules (adblock.rs reads them). Written for this browser from uBlock Origin's public description of
// what each one does (its scriptlet documentation); none of its code is used.
//
// Each section after a `//@name` line is one scriptlet, a function taking the rule's arguments as
// strings. adblock.rs puts in a site's script only the sections its rules use, after `//@helpers`.
//@helpers
const H = (() => {
    const win = window;
    // A needle: "/regex/flags" or plain text (empty matches anything). "!" in front negates it.
    const needle = (s) => {
        s = s === undefined ? '' : String(s);
        let not = false;
        if (s.startsWith('!')) { not = true; s = s.slice(1); }
        let re;
        const m = /^\/(.+)\/([gimsu]*)$/.exec(s);
        if (m) { try { re = new RegExp(m[1], m[2].replace('g', '')); } catch (e) { re = null; } }
        const test = (t) => {
            t = String(t);
            const hit = s === '' ? true : re ? re.test(t) : t.includes(s);
            return not ? !hit : hit;
        };
        return { test, empty: s === '' };
    };
    // A rule's value, as the lists write them.
    const value = (v) => {
        switch (v) {
            case undefined: case 'undefined': return undefined;
            case 'false': return false;
            case 'true': return true;
            case 'null': return null;
            case "''": case 'emptyStr': case '': return '';
            case '[]': case 'emptyArr': return [];
            case '{}': case 'emptyObj': return {};
            case 'noopFunc': return function () {};
            case 'trueFunc': return function () { return true; };
            case 'falseFunc': return function () { return false; };
            case 'throwFunc': return function () { throw new Error(); };
            case 'noopCallbackFunc': return function () { return function () {}; };
            case 'yes': return 'yes';
            case 'no': return 'no';
        }
        if (/^-?\d+(\.\d+)?$/.test(v)) return Number(v);
        return v;
    };
    // A property chain ("a.b.c") on window, kept to `make(owner, prop)` however late its parents come.
    const onChain = (chain, make) => {
        const trap = (owner, parts) => {
            const prop = parts[0];
            if (parts.length === 1) { make(owner, prop); return; }
            const rest = parts.slice(1);
            let v = owner[prop];
            if (v instanceof Object) { trap(v, rest); }
            try {
                Object.defineProperty(owner, prop, {
                    configurable: true,
                    get() { return v; },
                    set(nv) { v = nv; if (nv instanceof Object) trap(nv, rest); },
                });
            } catch (e) {}
        };
        trap(win, chain.split('.'));
    };
    // Paths through parsed JSON ("a.b", "a.[].b", "*" for any key) — removed where found.
    const prune = (obj, paths) => {
        let did = false;
        const walk = (o, parts) => {
            if (!(o instanceof Object)) return;
            const [p, ...rest] = parts;
            if (p === '[]' || p === '[-]' || p === '*') {
                for (const k of Object.keys(o)) {
                    if (rest.length === 0) { delete o[k]; did = true; } else walk(o[k], rest);
                }
                return;
            }
            if (!(p in o)) return;
            if (rest.length === 0) { delete o[p]; did = true; } else walk(o[p], rest);
        };
        for (const path of paths) walk(obj, path.split('.'));
        return did;
    };
    const has = (obj, path) => {
        let o = obj;
        for (const p of path.split('.')) { if (!(o instanceof Object) || !(p in o)) return false; o = o[p]; }
        return true;
    };
    // Something to run as the page is built: now, and for whatever is added later.
    const watch = (fn) => {
        const run = () => { try { fn(); } catch (e) {} };
        if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', run, { once: true }); else run();
        const mo = new MutationObserver(run);
        const start = () => mo.observe(document.documentElement || document, { childList: true, subtree: true });
        if (document.documentElement) start(); else document.addEventListener('readystatechange', start, { once: true });
    };
    const fnText = (f) => { try { return typeof f === 'function' ? f.toString() : String(f); } catch (e) { return ''; } };
    return { win, needle, value, onChain, prune, has, watch, fnText };
})();
//@set-constant
(chain, raw) => {
    const v = H.value(raw);
    H.onChain(chain, (owner, prop) => {
        try { Object.defineProperty(owner, prop, { configurable: true, get() { return v; }, set() {} }); } catch (e) {}
    });
}
//@abort-on-property-read
(chain) => {
    H.onChain(chain, (owner, prop) => {
        try { Object.defineProperty(owner, prop, { configurable: true, get() { throw new ReferenceError(prop); }, set() {} }); } catch (e) {}
    });
}
//@abort-on-property-write
(chain) => {
    H.onChain(chain, (owner, prop) => {
        try { Object.defineProperty(owner, prop, { configurable: true, get() { return undefined; }, set() { throw new ReferenceError(prop); } }); } catch (e) {}
    });
}
//@abort-current-script
(chain, text) => {
    const n = H.needle(text);
    H.onChain(chain, (owner, prop) => {
        let v = owner[prop];
        const check = () => {
            const s = document.currentScript;
            if (s instanceof HTMLScriptElement && n.test(s.src + '\n' + s.textContent)) throw new ReferenceError(prop);
        };
        try { Object.defineProperty(owner, prop, { configurable: true, get() { check(); return v; }, set(nv) { check(); v = nv; } }); } catch (e) {}
    });
}
//@abort-on-stack-trace
(chain, text) => {
    const n = H.needle(text);
    H.onChain(chain, (owner, prop) => {
        let v = owner[prop];
        const check = () => { if (n.test(new Error().stack || '')) throw new ReferenceError(prop); };
        try { Object.defineProperty(owner, prop, { configurable: true, get() { check(); return v; }, set(nv) { check(); v = nv; } }); } catch (e) {}
    });
}
//@addEventListener-defuser
(type, text) => {
    const t = H.needle(type), n = H.needle(text);
    const orig = EventTarget.prototype.addEventListener;
    EventTarget.prototype.addEventListener = new Proxy(orig, {
        apply(target, self, args) {
            if (t.test(args[0]) && n.test(H.fnText(args[1]))) return;
            return Reflect.apply(target, self, args);
        },
    });
}
//@no-setTimeout-if
(text, delay) => {
    const n = H.needle(text), d = H.needle(delay);
    H.win.setTimeout = new Proxy(H.win.setTimeout, {
        apply(target, self, args) {
            if (n.test(H.fnText(args[0])) && (d.empty || d.test(args[1] === undefined ? 0 : args[1]))) { args[0] = function () {}; }
            return Reflect.apply(target, self, args);
        },
    });
}
//@no-setInterval-if
(text, delay) => {
    const n = H.needle(text), d = H.needle(delay);
    H.win.setInterval = new Proxy(H.win.setInterval, {
        apply(target, self, args) {
            if (n.test(H.fnText(args[0])) && (d.empty || d.test(args[1] === undefined ? 0 : args[1]))) { args[0] = function () {}; }
            return Reflect.apply(target, self, args);
        },
    });
}
//@nano-setTimeout-booster
(text, delay, boost) => {
    const n = H.needle(text), want = delay ? Number(delay) : 1000, k = boost ? Number(boost) : 0.05;
    H.win.setTimeout = new Proxy(H.win.setTimeout, {
        apply(target, self, args) {
            if (n.test(H.fnText(args[0])) && Number(args[1] || 0) === want) args[1] = want * k;
            return Reflect.apply(target, self, args);
        },
    });
}
//@nano-setInterval-booster
(text, delay, boost) => {
    const n = H.needle(text), want = delay ? Number(delay) : 1000, k = boost ? Number(boost) : 0.05;
    H.win.setInterval = new Proxy(H.win.setInterval, {
        apply(target, self, args) {
            if (n.test(H.fnText(args[0])) && Number(args[1] || 0) === want) args[1] = want * k;
            return Reflect.apply(target, self, args);
        },
    });
}
//@no-window-open-if
(text) => {
    const n = H.needle(text);
    H.win.open = new Proxy(H.win.open, {
        apply(target, self, args) {
            if (n.test(args[0] === undefined ? '' : args[0])) {
                // A window that is never there, for scripts that look at what open() gave them.
                return new Proxy({}, { get(o, k) { return k === 'closed' ? false : typeof k === 'string' && k.startsWith('on') ? null : function () {}; }, set() { return true; } });
            }
            return Reflect.apply(target, self, args);
        },
    });
}
//@noeval
() => {
    H.win.eval = new Proxy(H.win.eval, { apply() { return undefined; } });
}
//@noeval-if
(text) => {
    const n = H.needle(text);
    H.win.eval = new Proxy(H.win.eval, { apply(target, self, args) { if (n.test(args[0])) return undefined; return Reflect.apply(target, self, args); } });
}
//@nowebrtc
() => {
    const Fake = function () { return { close() {}, createDataChannel() { return {}; }, createOffer() { return Promise.reject(new Error()); }, addEventListener() {}, removeEventListener() {} }; };
    for (const k of ['RTCPeerConnection', 'webkitRTCPeerConnection']) { if (k in H.win) { try { H.win[k] = Fake; } catch (e) {} } }
}
//@no-xhr-if
(spec) => {
    // "prop:value" pairs (url, method), or text the address must contain.
    const want = {};
    for (const part of (spec || '').split(/\s+/).filter(Boolean)) {
        const i = part.indexOf(':');
        if (i > 0 && /^[a-z]+$/.test(part.slice(0, i))) want[part.slice(0, i)] = H.needle(part.slice(i + 1)); else want.url = H.needle(part);
    }
    const hit = (info) => Object.keys(want).every((k) => want[k].test(info[k] || ''));
    const open = XMLHttpRequest.prototype.open, send = XMLHttpRequest.prototype.send;
    XMLHttpRequest.prototype.open = function (method, url) { this.__hsInfo = { method: String(method), url: String(url) }; return open.apply(this, arguments); };
    XMLHttpRequest.prototype.send = function () {
        if (this.__hsInfo && hit(this.__hsInfo)) {
            Object.defineProperties(this, { readyState: { value: 4 }, status: { value: 200 }, responseText: { value: '' }, response: { value: '' } });
            setTimeout(() => { this.dispatchEvent(new Event('readystatechange')); this.dispatchEvent(new Event('load')); this.dispatchEvent(new Event('loadend')); }, 1);
            return;
        }
        return send.apply(this, arguments);
    };
}
//@no-fetch-if
(spec) => {
    const want = {};
    for (const part of (spec || '').split(/\s+/).filter(Boolean)) {
        const i = part.indexOf(':');
        if (i > 0 && /^[a-z]+$/.test(part.slice(0, i))) want[part.slice(0, i)] = H.needle(part.slice(i + 1)); else want.url = H.needle(part);
    }
    H.win.fetch = new Proxy(H.win.fetch, {
        apply(target, self, args) {
            const req = args[0], init = args[1] || {};
            const info = { url: req instanceof Request ? req.url : String(req), method: (init.method || (req instanceof Request ? req.method : 'GET')) };
            if (Object.keys(want).every((k) => want[k].test(info[k] || ''))) return Promise.resolve(new Response('', { status: 200 }));
            return Reflect.apply(target, self, args);
        },
    });
}
//@json-prune
(props, required) => {
    const paths = (props || '').split(/\s+/).filter((p) => p && p !== 'important' && p !== 'legacyImportant'), need = (required || '').split(/\s+/).filter(Boolean);
    const clean = (o) => { if (need.every((p) => H.has(o, p))) H.prune(o, paths); return o; };
    JSON.parse = new Proxy(JSON.parse, { apply(target, self, args) { return clean(Reflect.apply(target, self, args)); } });
    Response.prototype.json = new Proxy(Response.prototype.json, { apply(target, self, args) { return Reflect.apply(target, self, args).then(clean); } });
}
//@json-prune-fetch-response
(props, required, ...rest) => {
    const paths = (props || '').split(/\s+/).filter(Boolean), need = (required || '').split(/\s+/).filter(Boolean);
    // Optional "propsToMatch, url-needle" pair.
    let url = H.needle('');
    for (let i = 0; i + 1 < rest.length; i += 2) if (rest[i] === 'propsToMatch') url = H.needle(rest[i + 1].replace(/^url:/, ''));
    H.win.fetch = new Proxy(H.win.fetch, {
        apply(target, self, args) {
            const u = args[0] instanceof Request ? args[0].url : String(args[0]);
            const p = Reflect.apply(target, self, args);
            if (!url.test(u)) return p;
            return p.then((r) => r.clone().json().then((o) => {
                if (!need.every((q) => H.has(o, q))) return r;
                H.prune(o, paths);
                return new Response(JSON.stringify(o), { status: r.status, statusText: r.statusText, headers: r.headers });
            }).catch(() => r));
        },
    });
}
//@trusted-replace-xhr-response
(pattern, replacement, url) => {
    const m = /^\/(.+)\/([gimsu]*)$/.exec(pattern || '');
    const re = m ? new RegExp(m[1], m[2].includes('g') ? m[2] : m[2] + 'g') : new RegExp((pattern || '').replace(/^'|'$/g, '').replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'g');
    const rep = (replacement || '').replace(/^'|'$/g, '');
    const u = H.needle(url);
    const open = XMLHttpRequest.prototype.open;
    XMLHttpRequest.prototype.open = function (method, url2) {
        if (u.test(url2)) {
            this.addEventListener('readystatechange', () => {
                if (this.readyState !== 4) return;
                try {
                    const text = String(this.responseText);
                    const out = text.replace(re, rep);
                    if (out !== text) {
                        if (typeof DEBUG !== 'undefined' && DEBUG) console.log('[hs-scriptlet] xhr rewritten: ' + url2);
                        Object.defineProperty(this, 'responseText', { value: out });
                        Object.defineProperty(this, 'response', { value: out });
                    }
                } catch (e) {}
            });
        }
        return open.apply(this, arguments);
    };
}
//@trusted-replace-fetch-response
(pattern, replacement, url) => {
    const m = /^\/(.+)\/([gimsu]*)$/.exec(pattern || '');
    const re = m ? new RegExp(m[1], m[2].includes('g') ? m[2] : m[2] + 'g') : new RegExp((pattern || '').replace(/^'|'$/g, '').replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'g');
    const rep = (replacement || '').replace(/^'|'$/g, '');
    const u = H.needle(url);
    H.win.fetch = new Proxy(H.win.fetch, {
        apply(target, self, args) {
            const addr = args[0] instanceof Request ? args[0].url : String(args[0]);
            const p = Reflect.apply(target, self, args);
            if (!u.test(addr)) return p;
            return p.then((r) => r.clone().text().then((text) => {
                const out = text.replace(re, rep);
                if (typeof DEBUG !== 'undefined' && DEBUG) console.log('[hs-scriptlet] fetch ' + addr.slice(0, 80) + (out === text ? ' unchanged' : ' rewritten'));
                return out === text ? r : new Response(out, { status: r.status, statusText: r.statusText, headers: r.headers });
            }).catch(() => r));
        },
    });
}
//@href-sanitizer
(selector, source) => {
    const from = source || 'text';
    H.watch(() => {
        for (const a of document.querySelectorAll(selector)) {
            if (a.__hsClean) continue;
            a.__hsClean = true;
            let v = '';
            if (from === 'text') v = a.textContent.trim();
            else if (from.startsWith('?')) { try { v = new URL(a.href).searchParams.get(from.slice(1)) || ''; } catch (e) {} }
            else if (from.startsWith('[') && from.endsWith(']')) v = a.getAttribute(from.slice(1, -1)) || '';
            if (/^https?:\/\//.test(v)) a.setAttribute('href', v);
        }
    });
}
//@remove-attr
(attrs, selector) => {
    const names = (attrs || '').split('|').filter(Boolean);
    const sel = selector || names.map((a) => `[${a}]`).join(',');
    if (!sel) return;
    H.watch(() => { for (const el of document.querySelectorAll(sel)) for (const a of names) el.removeAttribute(a); });
}
//@remove-node-text
(nodeName, text) => {
    const name = H.needle(nodeName), n = H.needle(text);
    const done = new WeakSet();
    H.watch(() => {
        const walk = document.createTreeWalker(document.documentElement, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT);
        const gone = [];
        for (let node = walk.nextNode(); node; node = walk.nextNode()) {
            if (done.has(node)) continue;
            if (name.test(node.nodeName.toLowerCase()) && n.test(node.textContent)) { gone.push(node); done.add(node); }
        }
        for (const node of gone) node.textContent = '';
    });
}
//@replace-node-text
(nodeName, pattern, replacement) => {
    const name = H.needle(nodeName);
    const m = /^\/(.+)\/([gimsu]*)$/.exec(pattern || '');
    const re = m ? new RegExp(m[1], m[2]) : null;
    // Each element once: the replacement may still match what it made (a rule putting code in front
    // of a script's own would put it there again at every change of the page).
    const done = new WeakSet();
    H.watch(() => {
        for (const el of document.querySelectorAll(nodeName && !nodeName.startsWith('/') ? nodeName : '*')) {
            if (done.has(el) || !name.test(el.nodeName.toLowerCase()) || el.childElementCount) continue;
            done.add(el);
            const t = el.textContent;
            const out = re ? t.replace(re, replacement || '') : t.split(pattern).join(replacement || '');
            if (out !== t) el.textContent = out;
        }
    });
}
//@set-local-storage-item
(key, raw) => {
    try { if (raw === '$remove$') localStorage.removeItem(key); else { const v = H.value(raw); localStorage.setItem(key, v === undefined ? 'undefined' : typeof v === 'object' ? JSON.stringify(v) : String(v)); } } catch (e) {}
}
//@set-session-storage-item
(key, raw) => {
    try { if (raw === '$remove$') sessionStorage.removeItem(key); else { const v = H.value(raw); sessionStorage.setItem(key, v === undefined ? 'undefined' : typeof v === 'object' ? JSON.stringify(v) : String(v)); } } catch (e) {}
}
//@remove-cookie
(text) => {
    const n = H.needle(text);
    const clean = () => {
        for (const c of document.cookie.split(';')) {
            const name = c.split('=')[0].trim();
            if (!name || !n.test(name)) continue;
            const host = location.hostname.split('.');
            for (let i = 0; i < host.length; i++) {
                const d = host.slice(i).join('.');
                document.cookie = `${name}=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/; domain=${d}`;
            }
            document.cookie = `${name}=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/`;
        }
    };
    clean();
    window.addEventListener('beforeunload', clean);
    document.addEventListener('visibilitychange', clean);
}
//@set-cookie
(name, raw, path) => {
    const v = H.value(raw);
    const ok = ['', 'true', 'false', 'yes', 'no', 'ok', 'accept', 'reject', 'allow', 'deny', 'on', 'off', 'y', 'n', '0', '1', '-1'];
    if (typeof v !== 'number' && !ok.includes(String(v).toLowerCase())) return;
    document.cookie = `${encodeURIComponent(name)}=${encodeURIComponent(String(v))}; path=${path || '/'}`;
}
//@trusted-set-cookie
(name, raw, offset, path) => {
    document.cookie = `${encodeURIComponent(name)}=${encodeURIComponent(raw || '')}; path=${path || '/'}`;
}
//@refresh-defuser
() => {
    H.watch(() => { for (const m of document.querySelectorAll('meta[http-equiv="refresh" i]')) m.remove(); });
}
//@nobab
() => {
    // BlockAdBlock and its copies: a detector that always finds nothing.
    const Fake = function () {};
    Fake.prototype = { check() {}, emitEvent() {}, clearEvent() {}, setOption() { return this; }, onDetected() { return this; }, onNotDetected(f) { try { f(); } catch (e) {} return this; } };
    for (const k of ['BlockAdBlock', 'blockAdBlock', 'SniffAdBlock', 'sniffAdBlock']) { try { H.win[k] = k[0] === k[0].toUpperCase() ? Fake : new Fake(); } catch (e) {} }
}
//@nofab
() => {
    const Fake = function () {};
    Fake.prototype = { check() {}, emitEvent() {}, clearEvent() {}, setOption() { return this; }, onDetected() { return this; }, onNotDetected(f) { try { f(); } catch (e) {} return this; } };
    for (const k of ['FuckAdBlock', 'fuckAdBlock']) { try { H.win[k] = k[0] === 'F' ? Fake : new Fake(); } catch (e) {} }
}
//@popads-dummy
() => {
    for (const k of ['PopAds', 'popns']) { try { Object.defineProperty(H.win, k, { configurable: true, get() { return {}; }, set() {} }); } catch (e) {} }
}
//@popads.net
() => {
    for (const k of ['_pop', '_popAds', 'popAds']) { try { Object.defineProperty(H.win, k, { configurable: true, get() { throw new ReferenceError(k); }, set() {} }); } catch (e) {} }
}
//@json-prune-xhr-response
(props, required, ...rest) => {
    const paths = (props || '').split(/\s+/).filter(Boolean), need = (required || '').split(/\s+/).filter(Boolean);
    let url = H.needle('');
    for (let i = 0; i + 1 < rest.length; i += 2) if (rest[i] === 'propsToMatch') url = H.needle(rest[i + 1].replace(/^url:/, ''));
    const open = XMLHttpRequest.prototype.open;
    XMLHttpRequest.prototype.open = function (method, addr) {
        if (url.test(addr)) {
            this.addEventListener('readystatechange', () => {
                if (this.readyState !== 4) return;
                try {
                    const o = JSON.parse(String(this.responseText));
                    if (!need.every((q) => H.has(o, q)) || !H.prune(o, paths)) return;
                    const out = JSON.stringify(o);
                    Object.defineProperty(this, 'responseText', { value: out });
                    Object.defineProperty(this, 'response', { value: this.responseType === 'json' ? o : out });
                } catch (e) {}
            });
        }
        return open.apply(this, arguments);
    };
}
//@trusted-prevent-dom-bypass
(method, prop) => {
    // A frame made to get an untouched copy of something (fetch, Request) gets ours instead.
    const path = (method || '').split('.');
    let owner = H.win;
    for (const p of path.slice(0, -1)) { owner = owner && owner[p]; }
    const name = path[path.length - 1];
    if (!owner || typeof owner[name] !== 'function') return;
    const keys = (prop || '').split('.');
    const give = (w) => {
        try {
            let src = H.win, dst = w;
            for (const k of keys.slice(0, -1)) { src = src[k]; dst = dst[k]; }
            const k = keys[keys.length - 1];
            if (dst && src) dst[k] = src[k];
        } catch (e) {}
    };
    owner[name] = new Proxy(owner[name], {
        apply(target, self, args) {
            const r = Reflect.apply(target, self, args);
            try {
                const node = args[0];
                const frames = node instanceof HTMLIFrameElement ? [node] : node && node.querySelectorAll ? [...node.querySelectorAll('iframe')] : [];
                for (const f of frames) if (f.contentWindow) give(f.contentWindow);
            } catch (e) {}
            return r;
        },
    });
}
//@trusted-edit-inbound-object
(fnPath, argIndex, expr) => {
    // uBlock's JSON-path edits, as its documentation gives them: from the object, `.a.b` goes down,
    // `[?...]` keeps what passes a test (`.p` is there, `!.p` isn't, `.p=="v"`, `.p*="v"` contains,
    // `.p=/re/` matches), then `+={...}` merges, `=repl({"regex","replacement"})` rewrites a string,
    // `=value` sets.
    const steps = [];
    let i = 0, edit = null;
    const src = expr || '';
    while (i < src.length) {
        if (src[i] === '.') {
            let j = i + 1;
            while (j < src.length && /[\w$-]/.test(src[j])) j++;
            steps.push({ down: src.slice(i + 1, j) });
            i = j;
        } else if (src.startsWith('[?', i)) {
            let depth = 0, j = i, q = null;
            for (; j < src.length; j++) {
                const c = src[j];
                if (q) { if (c === q && src[j - 1] !== '\\') q = null; continue; }
                if (c === '"' || c === "'") { q = c; continue; }
                if (c === '[') depth++;
                if (c === ']') { depth--; if (depth === 0) break; }
            }
            steps.push({ test: src.slice(i + 2, j) });
            i = j + 1;
        } else if (src.startsWith('+=', i)) { edit = { merge: src.slice(i + 2) }; break; }
        else if (src[i] === '=') { edit = { set: src.slice(i + 1) }; break; }
        else i++;
    }
    const get = (o, path) => { for (const p of path.split('.').filter(Boolean)) { if (!(o instanceof Object)) return undefined; o = o[p]; } return o; };
    const passes = (node, t) => {
        let not = false;
        if (t.startsWith('!')) { not = true; t = t.slice(1); }
        const m = /^((?:\.[\w$-]+)+)\s*(==|\*=|\^=|\$=|=)?\s*(.*)$/.exec(t);
        if (!m) return false;
        const v = get(node, m[1]);
        let ok;
        if (!m[2]) ok = v !== undefined;
        else {
            const want = m[3];
            if (m[2] === '=' && /^\/.*\/[a-z]*$/.test(want)) { const r = /^\/(.*)\/([a-z]*)$/.exec(want); ok = typeof v === 'string' && new RegExp(r[1], r[2]).test(v); }
            else {
                let w; try { w = JSON.parse(want); } catch (e) { w = want; }
                const sv = typeof v === 'string' ? v : JSON.stringify(v);
                ok = m[2] === '==' ? v === w : m[2] === '*=' ? sv !== undefined && sv.includes(w) : m[2] === '^=' ? sv !== undefined && sv.startsWith(w) : m[2] === '$=' ? sv !== undefined && sv.endsWith(w) : v === w;
            }
        }
        return not ? !ok : ok;
    };
    const apply = (root) => {
        if (!(root instanceof Object) || !edit) return;
        let nodes = [{ owner: null, key: null, node: root }];
        for (const st of steps) {
            if (st.down !== undefined) nodes = nodes.filter((n) => n.node instanceof Object && st.down in n.node).map((n) => ({ owner: n.node, key: st.down, node: n.node[st.down] }));
            else nodes = nodes.filter((n) => passes(n.node, st.test));
            if (!nodes.length) return;
        }
        for (const n of nodes) {
            if (edit.merge !== undefined) { try { Object.assign(n.node, JSON.parse(edit.merge)); } catch (e) {} }
            else if (n.owner) {
                const r = /^repl\((.*)\)$/.exec(edit.set);
                if (r) {
                    try {
                        const spec = JSON.parse(r[1]);
                        const rm = /^\/(.*)\/([a-z]*)$/.exec(spec.regex);
                        const re = rm ? new RegExp(rm[1], rm[2]) : new RegExp(spec.regex);
                        if (typeof n.node === 'string') n.owner[n.key] = n.node.replace(re, spec.replacement);
                    } catch (e) {}
                } else { let v; try { v = JSON.parse(edit.set); } catch (e) { v = edit.set; } n.owner[n.key] = v; }
            }
        }
    };
    const path = (fnPath || '').split('.');
    let owner = H.win;
    for (const p of path.slice(0, -1)) owner = owner && owner[p];
    const name = path[path.length - 1];
    if (!owner || typeof owner[name] !== 'function') return;
    const at = Number(argIndex) || 0;
    owner[name] = new Proxy(owner[name], {
        apply(target, self, args) {
            try { apply(args[at]); } catch (e) {}
            return Reflect.apply(target, self, args);
        },
    });
}
