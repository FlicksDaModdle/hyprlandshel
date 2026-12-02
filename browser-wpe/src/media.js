// What a page plays, for the desktop's media controls (MPRIS, src/mpris.rs): its audio and video,
// what the site says about it (the Media Session API) or else the page's title, and a way in for
// play, pause, next, previous and seeking. Runs in the page's own world, before its scripts, so the
// handlers a site gives navigator.mediaSession are seen.
(() => {
    if (window.__hsMedia || window.top !== window) return;
    const post = (o) => {
        o.href = location.href;
        try { window.webkit.messageHandlers.hsMedia.postMessage(JSON.stringify(o)); } catch (e) {}
    };
    const handlers = {};
    const ms = navigator.mediaSession;
    if (ms && ms.setActionHandler) {
        const orig = ms.setActionHandler.bind(ms);
        ms.setActionHandler = (action, fn) => {
            handlers[action] = fn || null;
            try { orig(action, fn); } catch (e) {}
            later();
        };
    }
    // The element that matters: one playing, else the last one that played, else the biggest.
    let last = null;
    const pick = () => {
        const all = Array.from(document.querySelectorAll('video, audio'));
        const playing = all.find((m) => !m.paused && !m.ended && m.readyState > 2);
        if (playing) return (last = playing);
        if (last && last.isConnected) return last;
        return all.filter((m) => m.duration > 0).sort((a, b) => (b.clientWidth * b.clientHeight) - (a.clientWidth * a.clientHeight))[0] || null;
    };
    const art = (md) => {
        const list = (md && md.artwork) || [];
        if (!list.length) return '';
        const size = (a) => parseInt(String(a.sizes || '0').split('x')[0], 10) || 0;
        const best = list.slice().sort((a, b) => size(b) - size(a))[0];
        try { return new URL(best.src, location.href).href; } catch (e) { return best.src || ''; }
    };
    const bufferedTo = (m) => {
        try {
            const b = m.buffered;
            for (let i = 0; i < b.length; i++) if (b.start(i) <= m.currentTime + 0.5 && b.end(i) >= m.currentTime) return b.end(i);
        } catch (e) {}
        return 0;
    };
    let player = null;
    let sent = '';
    const report = () => {
        const m = pick();
        const md = ms && ms.metadata;
        const o = m ? {
            has: true,
            playing: !m.paused && !m.ended,
            title: (md && md.title) || document.title || location.hostname,
            artist: (md && md.artist) || '',
            album: (md && md.album) || '',
            art: art(md),
            duration: isFinite(m.duration) ? m.duration : 0,
            position: m.currentTime || 0,
            rate: m.playbackRate || 1,
            next: !!handlers.nexttrack,
            prev: !!handlers.previoustrack,
            video: m.tagName === 'VIDEO',
            volume: m.volume,
            muted: m.muted,
            buffered: bufferedTo(m),
            subs: !!(player && player.hasSubs),
        } : { has: false };
        // Position moves on its own: sent only with something else, or when it jumps.
        const key = JSON.stringify(Object.assign({}, o, { position: Math.round((o.position || 0) / 5), buffered: Math.round((o.buffered || 0) / 10) }));
        if (key !== sent) {
            sent = key;
            post(o);
        }
    };
    let pending = 0;
    const later = () => {
        if (!pending) pending = setTimeout(() => { pending = 0; report(); }, 120);
    };
    for (const ev of ['play', 'playing', 'pause', 'ended', 'loadedmetadata', 'durationchange', 'emptied', 'ratechange', 'volumechange', 'progress']) {
        document.addEventListener(ev, later, true);
    }
    // A seek is said at once: the controls show the new place.
    document.addEventListener('seeked', () => { sent = ''; later(); }, true);
    // A site that changes its track's details without a media event (a playlist's next song).
    setInterval(report, 2000);
    const call = (action, extra) => {
        if (handlers[action]) {
            try { handlers[action](Object.assign({ action }, extra || {})); return true; } catch (e) {}
        }
        return false;
    };
    // Picture-in-picture. The video is drawn on a surface of the browser's own over the whole page (a
    // canvas in a closed shadow root, on top of everything), only the video's picture and the layers
    // sites draw subtitles on, and the subtitles that are text; the small window shows that surface and
    // puts its own controls over it, the same for every site. A video under DRM cannot be drawn: then
    // the window shows the video's part of the page as it is.
    const PIP = 'data-hs-pip';
    const SUBS = '[class*="subtitle" i],[class*="caption" i],[class*="captions" i],.vjs-text-track-display,.jw-captions,.plyr__captions,.shaka-text-container,.ytp-caption-window-container,.art-subtitle';
    const fit = (w, h, bw, bh) => { const k = Math.min(bw / w, bh / h); return { w: w * k, h: h * k, x: (bw - w * k) / 2, y: (bh - h * k) / 2 }; };
    const overlap = (a, b) => Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left)) * Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
    const makePlayer = (v) => {
        if (v.mediaKeys || v.webkitKeys) return null;
        const host = document.createElement('hs-pip');
        host.style.cssText = 'all:initial!important;position:fixed!important;inset:0!important;z-index:2147483647!important;background:#000!important;pointer-events:none!important;display:block!important';
        const root = host.attachShadow({ mode: 'closed' });
        const cv = document.createElement('canvas');
        cv.style.cssText = 'position:absolute;display:block';
        const sub = document.createElement('div');
        sub.style.cssText = 'position:absolute;text-align:center;color:#fff;font:600 16px system-ui,sans-serif;line-height:1.25;white-space:pre-line;text-shadow:0 0 4px #000,0 1px 3px #000,0 0 1px #000;pointer-events:none';
        const line = document.createElement('span');
        line.style.cssText = 'display:inline;padding:1px 8px;border-radius:5px;-webkit-box-decoration-break:clone;box-decoration-break:clone';
        sub.append(line);
        root.append(cv, sub);
        document.documentElement.append(host);
        const ctx = cv.getContext('2d');
        const p = { v, host, cv, sub, ctx, layers: [], texts: [], scan: 0, box: null, hasSubs: false, timer: 0, stop: false, subsOn: true, lift: 0 };
        const rescan = () => {
            const vr = v.getBoundingClientRect();
            const va = Math.max(1, vr.width * vr.height);
            // Canvases over the video (subtitle renderers such as libass's), and the site's subtitle text.
            p.layers = Array.from(document.querySelectorAll('canvas')).filter((c) => {
                if (c === cv) return false;
                const r = c.getBoundingClientRect();
                const a = r.width * r.height;
                return a > va * 0.2 && overlap(r, vr) > a * 0.5;
            });
            // Only what is the size of subtitles: not a player's whole box that has "caption" in a name.
            const subs = Array.from(document.querySelectorAll(SUBS)).filter((e) => {
                const r = e.getBoundingClientRect();
                return overlap(r, vr) > 0 && r.height < vr.height * 0.45 && (e.innerText || '').length < 400;
            });
            p.texts = subs.filter((e) => !subs.some((o) => o !== e && o.contains(e)));
        };
        const draw = () => {
            if (p.stop) return;
            const W = innerWidth, H = innerHeight, dpr = devicePixelRatio || 1;
            const vw = v.videoWidth || 16, vh = v.videoHeight || 9;
            const b = fit(vw, vh, W, H);
            const key = [W, H, vw, vh, dpr].join();
            if (p.boxKey !== key) {
                p.boxKey = key;
                p.box = b;
                Object.assign(cv.style, { left: b.x + 'px', top: b.y + 'px', width: b.w + 'px', height: b.h + 'px' });
                cv.width = Math.max(1, Math.round(b.w * dpr));
                cv.height = Math.max(1, Math.round(b.h * dpr));
                Object.assign(sub.style, { left: b.x + b.w * 0.05 + 'px', width: b.w * 0.9 + 'px', bottom: (H - b.y - b.h) + Math.max(b.h * 0.07, p.lift * b.h) + 'px', transition: 'bottom .16s ease-out', fontSize: Math.max(12, b.h * 0.055) + 'px' });
            }
            if (Date.now() - p.scan > 1000) { p.scan = Date.now(); rescan(); }
            try {
                ctx.drawImage(v, 0, 0, cv.width, cv.height);
                // The page's subtitle layers, where they are over the video's picture.
                const vr = v.getBoundingClientRect();
                const c = fit(vw, vh, vr.width, vr.height);
                const s = cv.width / Math.max(1, c.w);
                if (p.subsOn) for (const l of p.layers) {
                    const r = l.getBoundingClientRect();
                    if (l.width && l.height) ctx.drawImage(l, (r.left - vr.left - c.x) * s, (r.top - vr.top - c.y) * s, r.width * s, r.height * s);
                }
            } catch (e) {}
            // Subtitles that are text: the video's own tracks shown, and the site's.
            let text = [];
            for (const t of Array.from(v.textTracks || [])) {
                if (t.mode !== 'showing' || !t.activeCues) continue;
                for (const c of Array.from(t.activeCues)) if (c.text) text.push(c.text.replace(/<[^>]+>/g, ''));
            }
            for (const e of p.texts) { const x = (e.innerText || '').trim(); if (x) text.push(x); }
            p.hasSubs = p.hasSubs || text.length > 0 || p.layers.length > 0 || Array.from(v.textTracks || []).length > 0;
            const t = p.subsOn ? text.join('\n') : '';
            if (line.textContent !== t) {
                line.textContent = t;
                line.style.background = t ? 'rgba(0,0,0,.45)' : 'none';
            }
            p.last = Date.now();
        };
        // Each new picture of the video. WebKit can drop the callback (a video looping, a seek): asked
        // again when one has not come for a while.
        const tick = () => { p.armed = 0; draw(); arm(); };
        const arm = () => {
            if (p.stop || !v.requestVideoFrameCallback || v.paused) return;
            if (p.armed && Date.now() - p.armed < 400) return;
            p.armed = Date.now();
            v.requestVideoFrameCallback(tick);
        };
        // And a few times a second regardless (paused, the subtitles change; no frame callbacks).
        p.timer = setInterval(() => { if (Date.now() - (p.last || 0) > 120) draw(); arm(); }, 100);
        v.addEventListener('play', p.onplay = () => { draw(); arm(); });
        draw();
        arm();
        return p;
    };
    const dropPlayer = () => {
        if (!player) return;
        player.stop = true;
        clearInterval(player.timer);
        player.v.removeEventListener('play', player.onplay);
        player.host.remove();
        player = null;
    };
    const unpip = () => { dropPlayer(); document.querySelectorAll('[' + PIP + ']').forEach((e) => e.removeAttribute(PIP)); };
    const rect = (v) => {
        const vw = v.videoWidth || 16, vh = v.videoHeight || 9;
        if (player && player.v === v && player.box) {
            const b = player.box;
            return { x: b.x, y: b.y, w: b.w, h: b.h, dpr: devicePixelRatio || 1, vw, vh, clean: true };
        }
        const r = v.getBoundingClientRect();
        return { x: r.left, y: r.top, w: r.width, h: r.height, dpr: devicePixelRatio || 1, vw, vh, clean: false };
    };
    const pip = (m) => {
        unpip();
        const vs = Array.from(document.querySelectorAll('video'));
        const area = (a, b) => (b.clientWidth * b.clientHeight) - (a.clientWidth * a.clientHeight);
        const v = (m && m.tagName === 'VIDEO') ? m : (vs.find((x) => !x.paused) || vs.filter((x) => x.readyState > 0).sort(area)[0] || vs.sort(area)[0]);
        if (!v) return '';
        v.setAttribute(PIP, '1');
        last = v;
        try { player = makePlayer(v); } catch (e) { player = null; }
        if (!player) {
            const r = v.getBoundingClientRect();
            if (r.top < 0 || r.bottom > innerHeight || r.left < 0 || r.right > innerWidth) v.scrollIntoView({ block: 'center', inline: 'center' });
        }
        later();
        return JSON.stringify(rect(v));
    };
    const pipRect = () => {
        const v = document.querySelector('video[' + PIP + ']');
        return v ? JSON.stringify(rect(v)) : '';
    };
    window.__hsMedia = (action, value) => {
        const m = pick();
        if (action === 'pip') return pip(m);
        if (action === 'piprect') return pipRect();
        if (action === 'unpip') { unpip(); return 'ok'; }
        switch (action) {
            case 'play':
                if (!call('play') && m) m.play();
                break;
            case 'pause':
                if (!call('pause') && m) m.pause();
                break;
            case 'toggle':
                if (m && !m.paused) { if (!call('pause')) m.pause(); }
                else if (!call('play') && m) m.play();
                break;
            case 'stop':
                if (!call('stop') && m) m.pause();
                break;
            case 'next':
                call('nexttrack');
                break;
            case 'prev':
                if (!call('previoustrack') && m) m.currentTime = 0;
                break;
            case 'seekby':
                if (m) {
                    const to = Math.max(0, Math.min(m.duration || Infinity, m.currentTime + value));
                    if (!call('seekto', { seekTime: to })) m.currentTime = to;
                }
                break;
            case 'seekto':
                if (m && !call('seekto', { seekTime: value })) m.currentTime = value;
                break;
            case 'volume':
                if (m) { m.volume = Math.max(0, Math.min(1, value)); if (value > 0) m.muted = false; }
                break;
            case 'mute':
                if (m) m.muted = !m.muted;
                break;
            case 'rate':
                if (m && value > 0) m.playbackRate = value;
                break;
            case 'subslift':
                if (player && player.lift !== value) { player.lift = value; player.boxKey = ''; }
                break;
            case 'subs':
                if (player) { player.subsOn = !player.subsOn; player.boxKey = ''; }
                break;
        }
        later();
    };
    later();
})();
