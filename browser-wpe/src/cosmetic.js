// Generic element hiding, as uBlock Origin does it: the classes and ids on the page (and those that
// come later) are told to the browser, which answers with the hiding rules that need them; they are
// put on the page then. Rules that could match any page are not matched against every page this way.
// In a world of its own: the page cannot read the messages.
(() => {
    if (window.__hsCos) return;
    window.__hsCos = true;
    const seen = new Set();
    let pending = new Set();
    let timer = 0;
    let style = null;
    const add = (el) => {
        if (el.id) { const k = '#' + el.id; if (!seen.has(k)) { seen.add(k); pending.add(k); } }
        const c = el.classList;
        if (c) for (let i = 0; i < c.length; i++) { const k = '.' + c[i]; if (!seen.has(k)) { seen.add(k); pending.add(k); } }
    };
    const scan = (root) => {
        if (root.nodeType !== 1) return;
        add(root);
        const all = root.querySelectorAll('[id],[class]');
        for (let i = 0; i < all.length; i++) add(all[i]);
    };
    const put = (css) => {
        if (!css) return;
        if (!style || !style.isConnected) {
            style = document.createElement('style');
            (document.head || document.documentElement).append(style);
        }
        style.append(document.createTextNode(css));
    };
    const flush = async () => {
        timer = 0;
        if (!pending.size) return;
        const keys = Array.from(pending);
        pending = new Set();
        try {
            const css = await webkit.messageHandlers.hsCos.postMessage(JSON.stringify({ h: location.href, k: keys }));
            put(css);
        } catch (e) {}
    };
    const later = (wait) => { if (!timer) timer = setTimeout(flush, wait); };
    new MutationObserver((list) => {
        for (const m of list) {
            if (m.type === 'attributes') add(m.target);
            else for (const n of m.addedNodes) scan(n);
        }
        if (pending.size) later(seen.size < 200 ? 0 : 60);
    }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'id'] });
    if (document.documentElement) scan(document.documentElement);
    later(0);
})();
