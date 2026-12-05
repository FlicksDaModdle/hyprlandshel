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
    // The page is looked through now and then, not watched: being told of its changes (even doing
    // nothing with them) cost a busy page a tenth of its speed. Often while it arrives and after a
    // scroll or a click, which is when more comes; then every second, every two when nothing new has
    // turned up for a while, and the longer a look takes (a very large page) the further apart.
    let looked = 0;
    let rounds = 0;
    let quiet = 0;
    let due = 0;
    let spacing = 0;
    const look = async () => {
        timer = 0;
        let cost = 0;
        if (!document.hidden && document.documentElement) {
            looked = performance.now();
            scan(document.documentElement);
            cost = performance.now() - looked;
        }
        const arriving = rounds++ < 3;
        quiet = pending.size || arriving ? 0 : quiet + 1;
        const base = arriving ? 500 : quiet < 15 ? 1200 : 2000;
        spacing = cost * 200;
        later(Math.max(base, spacing));
        if (!pending.size) return;
        const keys = Array.from(pending);
        pending = new Set();
        try {
            put(await webkit.messageHandlers.hsCos.postMessage(JSON.stringify({ h: location.href, k: keys })));
        } catch (e) {}
    };
    const later = (wait) => {
        const at = performance.now() + wait;
        if (timer && due <= at) return;
        clearTimeout(timer);
        due = at;
        timer = setTimeout(look, wait);
    };
    const soon = () => { quiet = 0; if (performance.now() - looked > Math.max(1000, spacing)) later(300); };
    for (const ev of ['scroll', 'click', 'keyup', 'visibilitychange']) addEventListener(ev, soon, { capture: true, passive: true });
    addEventListener('DOMContentLoaded', () => later(0), true);
    addEventListener('load', () => later(100), true);
    look();
})();
