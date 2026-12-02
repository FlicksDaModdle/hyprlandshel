// What the blocker stopped, for the count on its shield: a picture, script, style sheet or frame of the
// page that failed to load is told to the browser, which counts it if its server is one the lists block.
// In a world of its own: the page cannot see this, and nothing of the page is read but the address.
addEventListener("error", (e) => {
    const t = e.target;
    if (!t || t === window || !t.tagName) return;
    const u = t.currentSrc || t.src || t.href || t.data;
    if (typeof u === "string" && /^https?:/.test(u)) {
        try { webkit.messageHandlers.hsBlk.postMessage(JSON.stringify({ href: location.href, url: u })); } catch (_) {}
    }
}, true);
