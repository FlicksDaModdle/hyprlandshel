// The element picker ("Block an element"): the element under the pointer is outlined; a click picks it,
// Up and Down widen to its parent and back, Escape stops. The promise gives the CSS selector picked
// (the element is hidden at once), or null. Runs in a world of its own: the page cannot see or stop it.
return new Promise((resolve) => {
    const accent = ACCENT;
    const box = document.createElement("div");
    const tag = document.createElement("div");
    const css = (el, s) => { for (const k in s) el.style.setProperty(k, s[k], "important"); };
    css(box, { position: "fixed", "z-index": "2147483647", "pointer-events": "none", border: "2px solid " + accent, background: accent + "22", "border-radius": "4px", transition: "all 60ms ease-out", display: "none" });
    css(tag, { position: "fixed", "z-index": "2147483647", "pointer-events": "none", background: "#111c", color: "#fff", font: "12px/1.4 system-ui, sans-serif", padding: "3px 8px", "border-radius": "6px", "max-width": "60vw", overflow: "hidden", "white-space": "nowrap", "text-overflow": "ellipsis", display: "none" });
    document.documentElement.append(box, tag);
    let cur = null;
    const stack = [];
    // Started from a right-click: on what was under it, kept until the pointer clearly moves away.
    const START = START_AT;
    let hold = !!START, from = null;

    // Names that look made up by a build tool (hashes, long numbers) say nothing that lasts.
    const lasting = (n) => n && n.length < 40 && !/\d{3,}|[a-z]+-[a-zA-Z0-9]{5,}$|^[a-zA-Z0-9_-]{12,}$/.test(n) && /^[a-zA-Z_][\w-]*$/.test(n);
    function part(el) {
        if (el.id && lasting(el.id)) return "#" + CSS.escape(el.id);
        let s = el.localName;
        const cls = [...el.classList].filter(lasting).slice(0, 3);
        if (cls.length) s += cls.map((c) => "." + CSS.escape(c)).join("");
        return s;
    }
    function selector(el) {
        const parts = [];
        for (let e = el; e && e.nodeType === 1 && e !== document.documentElement; e = e.parentElement) {
            let p = part(e);
            const parent = e.parentElement;
            if (parent && !p.startsWith("#")) {
                const same = [...parent.children].filter((c) => c.matches(p));
                if (same.length > 1) p += ":nth-of-type(" + ([...parent.children].filter((c) => c.localName === e.localName).indexOf(e) + 1) + ")";
            }
            parts.unshift(p);
            const s = parts.join(" > ");
            try {
                if (document.querySelectorAll(s).length === 1 && (p.startsWith("#") || parts.length >= 2)) return s;
            } catch (_) {}
            if (p.startsWith("#") || parts.length >= 6) break;
        }
        return parts.join(" > ");
    }
    function show(el) {
        cur = el;
        if (!el) { box.style.display = tag.style.display = "none"; return; }
        const r = el.getBoundingClientRect();
        css(box, { display: "block", left: r.left - 2 + "px", top: r.top - 2 + "px", width: r.width + "px", height: r.height + "px" });
        tag.textContent = selector(el) + "   ·   click to block · ↑↓ wider/narrower · Esc to stop";
        css(tag, { display: "block", left: Math.max(4, r.left) + "px", top: (r.top > 30 ? r.top - 28 : Math.min(innerHeight - 26, r.bottom + 6)) + "px" });
    }
    // The page itself is never picked: only what is on it.
    const pickable = (el) => el && el !== document.body && el !== document.documentElement ? el : null;
    const over = (e) => {
        if (hold) {
            if (!from) { from = [e.clientX, e.clientY]; return; }
            if (Math.hypot(e.clientX - from[0], e.clientY - from[1]) < 24) return;
            hold = false;
        }
        stack.length = 0;
        show(pickable(document.elementFromPoint(e.clientX, e.clientY)));
    };
    const stop = (e) => { e.preventDefault(); e.stopPropagation(); e.stopImmediatePropagation(); };
    function end(result) {
        removeEventListener("mousemove", over, true);
        removeEventListener("click", click, true);
        removeEventListener("mousedown", stop, true);
        removeEventListener("mouseup", stop, true);
        removeEventListener("keydown", key, true);
        box.remove();
        tag.remove();
        resolve(result);
    }
    function click(e) {
        stop(e);
        if (!cur) return;
        const s = selector(cur);
        cur.style.setProperty("display", "none", "important");
        end(s);
    }
    function key(e) {
        if (e.key === "Escape") { stop(e); end(null); }
        else if (e.key === "ArrowUp" && cur && pickable(cur.parentElement)) { stop(e); stack.push(cur); show(cur.parentElement); }
        else if (e.key === "ArrowDown" && stack.length) { stop(e); show(stack.pop()); }
        else if (e.key === "Enter" && cur) { click(e); }
    }
    addEventListener("mousemove", over, true);
    addEventListener("click", click, true);
    addEventListener("mousedown", stop, true);
    addEventListener("mouseup", stop, true);
    addEventListener("keydown", key, true);
    if (START) show(pickable(document.elementFromPoint(START[0], START[1])));
});
