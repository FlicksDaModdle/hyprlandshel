// Translating the page in view, in a world of its own (HS_TAB is set before this runs): its text,
// a block at a time (a paragraph, a heading, a list item), goes to the translator; what comes back
// replaces each piece of text where it was, so links, formatting and the page's own scripts keep
// working. The original is kept to put back. Text added later (as pages load more) follows.
(() => {
  if (window.hsTr) return;
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEXTAREA', 'INPUT', 'SELECT', 'OPTION', 'CODE', 'PRE', 'KBD', 'SAMP', 'VAR', 'SVG', 'MATH', 'CANVAS', 'IFRAME', 'TEMPLATE', 'OBJECT', 'EMBED', 'VIDEO', 'AUDIO', 'HEAD']);
  const INLINE = new Set(['A', 'ABBR', 'B', 'BDI', 'BDO', 'BR', 'CITE', 'DATA', 'DFN', 'EM', 'FONT', 'I', 'LABEL', 'MARK', 'Q', 'S', 'SMALL', 'SPAN', 'STRONG', 'SUB', 'SUP', 'TIME', 'U', 'WBR', 'DEL', 'INS', 'IMG']);
  const post = m => { m.tab = HS_TAB; webkit.messageHandlers.hsTr.postMessage(JSON.stringify(m)); };
  const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  const letter = /\p{L}/u;
  let gen = 0, on = false, seq = 0, total = 0, done = 0, timer = 0;
  let orig = new Map();      // text node -> its own text
  let ours = new WeakMap();  // text node -> what was put there
  const batches = new Map(); // seq -> [{nodes, parts}], of this generation
  let obs = null;

  const rejected = el => {
    const tag = el.tagName.toUpperCase();
    return SKIP.has(tag) || el.isContentEditable || el.getAttribute('translate') === 'no' || el.classList.contains('notranslate');
  };
  const blockOf = n => {
    let e = n.parentElement;
    while (e && INLINE.has(e.tagName.toUpperCase()) && e.parentElement) e = e.parentElement;
    return e;
  };
  // Every text node under `root` not yet translated, grouped by its block, in order.
  const collect = root => {
    const blocks = new Map();
    const walk = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
      acceptNode: n => n.nodeType === 1 ? (rejected(n) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_SKIP)
        : (letter.test(n.data) && !orig.has(n) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP),
    });
    if (root.nodeType === 3) {
      if (letter.test(root.data) && !orig.has(root) && root.parentElement && !root.parentElement.closest('script,style,noscript,textarea,code,pre,svg,[translate=no],.notranslate')) {
        blocks.set(blockOf(root), [root]);
      }
      return blocks;
    }
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const b = blockOf(n);
      if (!b) continue;
      if (!blocks.has(b)) blocks.set(b, []);
      blocks.get(b).push(n);
    }
    return blocks;
  };
  const send = blocks => {
    // What is in view goes first.
    const h = innerHeight;
    const list = [...blocks].map(([b, nodes]) => {
      const r = b.getBoundingClientRect();
      const d = r.bottom < 0 ? -r.bottom + h : r.top > h ? r.top : 0;
      return { d, nodes };
    }).sort((a, b) => a.d - b.d);
    let batch = [], chars = 0;
    const flush = () => {
      if (!batch.length) return;
      const s = ++seq;
      batches.set(s, batch);
      total += 1;
      post({ seq: s, texts: batch.map(x => x.html) });
      batch = []; chars = 0;
    };
    for (const { nodes } of list) {
      const parts = nodes.map(n => {
        const m = n.data.match(/^(\s*)([\s\S]*?)(\s*)$/);
        orig.set(n, n.data);
        return { lead: m[1], core: m[2], trail: m[3] };
      });
      const html = parts.map((p, k) => `${p.lead}<span data-k="${k}">${esc(p.core)}</span>${p.trail}`).join('');
      batch.push({ nodes, parts, html });
      chars += html.length;
      if (batch.length >= 24 || chars > 4000) flush();
    }
    flush();
    post({ progress: done, total });
  };
  window.hsTrDone = (s, out, error) => {
    const batch = batches.get(s);
    if (!batch) return;
    batches.delete(s);
    done += 1;
    if (!error && on) {
      const t = document.createElement('template');
      batch.forEach((x, i) => {
        if (typeof out[i] !== 'string') return;
        t.innerHTML = out[i];
        const got = x.parts.map(() => '');
        t.content.querySelectorAll('span[data-k]').forEach(sp => {
          const k = +sp.getAttribute('data-k');
          if (k >= 0 && k < got.length) got[k] += (got[k] ? ' ' : '') + sp.textContent;
        });
        x.nodes.forEach((n, k) => {
          if (n.data !== orig.get(n)) return; // the page changed it meanwhile
          // (Punctuation that moved to the start of a piece takes no space before it.)
          const lead = /^[.,;:!?)\]%]/.test(got[k]) ? '' : x.parts[k].lead;
          const v = lead + got[k] + x.parts[k].trail;
          ours.set(n, v);
          n.data = v;
        });
      });
    }
    post(error ? { error } : { progress: done, total });
  };
  const watch = () => {
    obs = new MutationObserver(recs => {
      const roots = new Set();
      for (const r of recs) {
        if (r.type === 'characterData') {
          const n = r.target;
          if (orig.has(n) && n.data !== ours.get(n) && n.data !== orig.get(n)) { orig.delete(n); roots.add(n); }
        } else {
          r.addedNodes.forEach(n => (n.nodeType === 1 || n.nodeType === 3) && roots.add(n));
        }
      }
      if (!roots.size) return;
      clearTimeout(timer);
      const g = gen;
      timer = setTimeout(() => {
        if (!on || g !== gen) return;
        const all = new Map();
        roots.forEach(r => { if (r.isConnected) collect(r).forEach((v, k) => all.set(k, (all.get(k) || []).concat(v))); });
        if (all.size) send(all);
      }, 350);
    });
    obs.observe(document.body || document.documentElement, { childList: true, subtree: true, characterData: true });
  };
  window.hsTrStart = () => {
    if (on) return;
    on = true;
    gen += 1;
    seq = 0; total = 0; done = 0;
    batches.clear();
    const blocks = collect(document.body || document.documentElement);
    if (!blocks.size) { post({ progress: 0, total: 0 }); return; }
    send(blocks);
    watch();
  };
  window.hsTrRestore = () => {
    on = false;
    gen += 1;
    if (obs) obs.disconnect();
    obs = null;
    batches.clear();
    orig.forEach((v, n) => { n.data = v; });
    orig = new Map();
    ours = new WeakMap();
  };
  window.hsTr = true;
})();
