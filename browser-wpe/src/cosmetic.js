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
    // The page is not followed change by change: being told of every element put in and taken out costs
    // a busy page a good part of its speed, however little is then done with them. At the first change
    // the watching stops; a little later the page is looked through once, and watched again.
    let watching = false;
    const watch = () => {
        watching = true;
        observer.observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'id'] });
    };
    const flush = async () => {
        timer = 0;
        const began = performance.now();
        if (document.documentElement) scan(document.documentElement);
        // Soon while a page is arriving; less often for one that never stops changing, and the less the
        // longer a look takes (a very large page).
        wait = Math.min(2000, Math.max(rounds++ < 20 ? 50 : 300, (performance.now() - began) * 50));
        if (!watching) watch();
        if (!pending.size) return;
        const keys = Array.from(pending);
        pending = new Set();
        try {
            put(await webkit.messageHandlers.hsCos.postMessage(JSON.stringify({ h: location.href, k: keys })));
        } catch (e) {}
    };
    let rounds = 0;
    let wait = 50;
    const observer = new MutationObserver(() => {
        observer.disconnect();
        watching = false;
        if (!timer) timer = setTimeout(flush, wait);
    });
    flush();
})();
