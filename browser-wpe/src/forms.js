// What is typed into forms, suggested again: under a field, the things that went into fields like
// it (by the kind of thing it asks for, its name or id), in a list of the browser's own. What a form
// sends is told to the browser to keep (not from private tabs; never passwords, card numbers, codes).
// In a world of its own: the page cannot see the list or the messages.
(() => {
    if (window.__hsForms) return;
    window.__hsForms = true;
    const TYPES = new Set(['text', 'email', 'tel', 'search', 'url', 'number', '']);
    const SECRET = /pass|pwd|card|cc-?(num|csc|exp)|cvc|cvv|csc|ssn|social.?sec|secret|otp|one.?time|token|captcha|\bpin\b|iban|routing|account.?(no|num)|verif|2fa|mfa/i;
    const NOISE = new Set(['on', 'off', 'shipping', 'billing', 'home', 'work', 'mobile', 'fax', 'pager']);
    const post = (m) => webkit.messageHandlers.hsForms.postMessage(JSON.stringify(m));

    const token = (el) => (el.getAttribute('autocomplete') || '').toLowerCase().split(/\s+/).filter((x) => x && !NOISE.has(x) && !x.startsWith('section-')).pop() || '';
    const guess = (s) => {
        s = s.toLowerCase();
        if (/e.?mail/.test(s)) return 'email';
        if (/phone|mobile|\btel\b|telephone/.test(s)) return 'tel';
        if (/zip|postal|postcode/.test(s)) return 'postal-code';
        if (/\bcity\b|\btown\b/.test(s)) return 'address-level2';
        if (/\bstate\b|province|county/.test(s)) return 'address-level1';
        if (/country/.test(s)) return 'country';
        if (/first.?name|given.?name|fname/.test(s)) return 'given-name';
        if (/last.?name|surname|family.?name|lname/.test(s)) return 'family-name';
        if (/full.?name|^name$|your.?name/.test(s)) return 'name';
        if (/company|organi[sz]ation/.test(s)) return 'organization';
        if (/address.?(line)?.?2|\bapt\b|suite/.test(s)) return 'address-line2';
        if (/address|street/.test(s)) return 'address-line1';
        return '';
    };
    const usable = (el) => {
        if (!(el instanceof HTMLInputElement) || !TYPES.has(el.type) || el.readOnly || el.disabled) return false;
        if ((el.getAttribute('autocomplete') || '').toLowerCase() === 'off' && !token(el)) return false;
        const t = token(el);
        if (t.startsWith('cc-') || t === 'one-time-code' || t.endsWith('password')) return false;
        return !SECRET.test(`${el.name} ${el.id} ${t}`);
    };
    // The names it is known by, the most telling first.
    const keys = (el) => {
        const g = guess(`${el.name} ${el.id} ${el.getAttribute('aria-label') || ''} ${el.placeholder || ''}`);
        return [...new Set([token(el), g, el.name, el.id].filter(Boolean))];
    };
    const sensitive = (v) => /^[\d -]{13,23}$/.test(v) && v.replace(/\D/g, '').length >= 13;

    // ── keeping what a form sends ──
    let lastSent = 0;
    const collect = (root) => {
        const now = Date.now();
        if (now - lastSent < 800) return;
        const fields = root instanceof HTMLFormElement ? Array.from(root.elements) : root ? [root] : [];
        const e = [];
        for (const el of fields) {
            if (!usable(el)) continue;
            const v = (el.value || '').trim();
            if (!v || v.length > 200 || sensitive(v)) continue;
            const k = keys(el)[0];
            if (k) e.push([k, v]);
        }
        if (!e.length) return;
        lastSent = now;
        try { post({ t: 'save', h: location.href, e }); } catch (err) {}
    };
    document.addEventListener('submit', (ev) => collect(ev.target), true);
    document.addEventListener('click', (ev) => {
        const b = ev.target instanceof Element && ev.target.closest('button, input[type=submit]');
        if (!b || (b.type && b.type !== 'submit')) return;
        collect(b.form || b.closest('form'));
    }, true);

    // ── the list of suggestions ──
    let host = null, box = null, items = [], sel = -1, field = null, asked = 0;
    const make = (theme) => {
        if (host && host.isConnected) return;
        host = document.createElement('hs-forms');
        host.style.cssText = 'all: initial; position: fixed; z-index: 2147483647; left: 0; top: 0;';
        const root = host.attachShadow({ mode: 'closed' });
        const [ground, ink, ink3, accent] = theme;
        const st = document.createElement('style');
        st.textContent = `
            .box { position: fixed; min-width: 180px; max-width: 420px; padding: 4px; border-radius: 10px; background: ${ground}; color: ${ink};
                   box-shadow: 0 8px 28px rgba(0,0,0,.28), 0 0 0 1px color-mix(in srgb, ${ink} 12%, transparent);
                   font: 13px/1.3 system-ui, sans-serif; display: none; }
            .row { padding: 7px 10px; border-radius: 7px; cursor: default; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
            .row.on { background: color-mix(in srgb, ${accent} 22%, transparent); }
            .row b { font-weight: 600; }
            .foot { padding: 4px 10px 3px; font-size: 11px; color: ${ink3}; }`;
        box = document.createElement('div');
        box.className = 'box';
        root.append(st, box);
        document.documentElement.append(host);
    };
    const hide = () => { if (box) box.style.display = 'none'; items = []; sel = -1; };
    const place = () => {
        if (!box || !field || box.style.display === 'none') return;
        const r = field.getBoundingClientRect();
        if (r.bottom < 0 || r.top > innerHeight) return hide();
        box.style.left = `${Math.max(4, Math.min(r.left, innerWidth - 200))}px`;
        box.style.minWidth = `${Math.max(180, r.width)}px`;
        const below = innerHeight - r.bottom;
        const h = box.offsetHeight;
        box.style.top = `${below < h + 8 && r.top > h + 8 ? r.top - h - 4 : r.bottom + 4}px`;
    };
    const draw = () => {
        box.textContent = '';
        const typed = (field.value || '').trim().toLowerCase();
        items.forEach((v, i) => {
            const row = document.createElement('div');
            row.className = 'row' + (i === sel ? ' on' : '');
            if (typed && v.toLowerCase().startsWith(typed)) {
                const b = document.createElement('b');
                b.textContent = v.slice(0, typed.length);
                row.append(b, document.createTextNode(v.slice(typed.length)));
            } else row.textContent = v;
            row.addEventListener('mousedown', (e) => { e.preventDefault(); pick(i); });
            row.addEventListener('mousemove', () => { if (sel !== i) { sel = i; draw(); } });
            box.append(row);
        });
        box.style.display = 'block';
        place();
    };
    const pick = (i) => {
        const v = items[i];
        if (v == null || !field) return;
        const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
        set.call(field, v);
        field.dispatchEvent(new Event('input', { bubbles: true }));
        field.dispatchEvent(new Event('change', { bubbles: true }));
        hide();
    };
    const ask = async (el) => {
        if (!usable(el)) return hide();
        field = el;
        const n = ++asked;
        let r = null;
        try { r = JSON.parse(await post({ t: 'ask', k: keys(el), p: el.value || '' }) || 'null'); } catch (e) {}
        if (n !== asked || field !== el || document.activeElement !== el) return;
        const list = (r && r.items) || [];
        // Only what would change the field.
        items = list.filter((v) => v !== el.value);
        if (!items.length) return hide();
        make(r.theme);
        sel = -1;
        draw();
    };
    document.addEventListener('input', (e) => { if (e.isTrusted && e.target === document.activeElement) ask(e.target); }, true);
    document.addEventListener('mousedown', (e) => {
        if (host && e.composedPath().includes(host)) return;
        const t = e.target;
        if (t instanceof HTMLInputElement && t === document.activeElement) ask(t); else hide();
    }, true);
    document.addEventListener('focusin', (e) => { if (e.target !== field) hide(); }, true);
    document.addEventListener('focusout', () => setTimeout(() => { if (document.activeElement !== field) hide(); }, 0), true);
    document.addEventListener('keydown', (e) => {
        const open = box && box.style.display !== 'none' && items.length;
        if (e.key === 'ArrowDown' && !open && e.target instanceof HTMLInputElement) { ask(e.target); return; }
        if (!open || e.target !== field) return;
        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            sel = e.key === 'ArrowDown' ? (sel + 1) % items.length : sel <= 0 ? items.length - 1 : sel - 1;
            draw();
            e.preventDefault();
            e.stopPropagation();
        } else if (e.key === 'Enter' && sel >= 0) {
            pick(sel);
            e.preventDefault();
            e.stopPropagation();
        } else if (e.key === 'Escape') {
            hide();
            e.stopPropagation();
        }
    }, true);
    addEventListener('scroll', place, true);
    addEventListener('resize', place);
})();
