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
        } : { has: false };
        // Position moves on its own: sent only with something else, or when it jumps.
        const key = JSON.stringify(Object.assign({}, o, { position: Math.round((o.position || 0) / 5) }));
        if (key !== sent) {
            sent = key;
            post(o);
        }
    };
    let pending = 0;
    const later = () => {
        if (!pending) pending = setTimeout(() => { pending = 0; report(); }, 120);
    };
    for (const ev of ['play', 'playing', 'pause', 'ended', 'loadedmetadata', 'durationchange', 'emptied', 'ratechange']) {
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
    // Picture-in-picture: the video brought into view, left as the page has it; where it is on the
    // page is said (the small window shows that part of the page).
    const PIP = 'data-hs-pip';
    const unpip = () => document.querySelectorAll('[' + PIP + ']').forEach((e) => e.removeAttribute(PIP));
    const rect = (v) => {
        const r = v.getBoundingClientRect();
        return { x: r.left, y: r.top, w: r.width, h: r.height, dpr: devicePixelRatio || 1, vw: v.videoWidth || 16, vh: v.videoHeight || 9 };
    };
    const pip = (m) => {
        unpip();
        const vs = Array.from(document.querySelectorAll('video'));
        const area = (a, b) => (b.clientWidth * b.clientHeight) - (a.clientWidth * a.clientHeight);
        const v = (m && m.tagName === 'VIDEO') ? m : (vs.find((x) => !x.paused) || vs.filter((x) => x.readyState > 0).sort(area)[0] || vs.sort(area)[0]);
        if (!v) return '';
        v.setAttribute(PIP, '1');
        last = v;
        const r = v.getBoundingClientRect();
        if (r.top < 0 || r.bottom > innerHeight || r.left < 0 || r.right > innerWidth) v.scrollIntoView({ block: 'center', inline: 'center' });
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
        }
        later();
    };
    later();
})();
