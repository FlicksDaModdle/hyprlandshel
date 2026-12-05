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
    // A style element for each answer: adding to one would have all of it read again each time.
    const put = (css) => {
        if (!css) return;
        const style = document.createElement('style');
        style.textContent = css;
        (document.head || document.documentElement).append(style);
    };
    // What came since the last look waits a moment, and is looked through a few milliseconds at a time:
    // never a long stop on a large page, and nothing for what was taken out again meanwhile.
    let added = [];
    const flush = async () => {
        timer = 0;
        const began = performance.now();
        while (added.length && performance.now() - began < 3) {
            const n = added.pop();
            if (n.isConnected) scan(n);
        }
        if (added.length) later(30);
        if (!pending.size) return;
        const keys = Array.from(pending);
        pending = new Set();
        try {
            put(await webkit.messageHandlers.hsCos.postMessage(JSON.stringify({ h: location.href, k: keys })));
        } catch (e) {}
    };
    const later = (wait) => { if (!timer) timer = setTimeout(flush, wait); };
    // Soon while a page is arriving; less often for one that never stops changing.
    let rounds = 0;
    new MutationObserver((list) => {
        for (const m of list) {
            if (m.type === 'attributes') add(m.target);
            else for (const n of m.addedNodes) if (n.nodeType === 1) added.push(n);
        }
        if (added.length || pending.size) later(rounds++ < 20 ? 30 : 120);
    }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'id'] });
    if (document.documentElement) scan(document.documentElement);
    later(0);
})();
