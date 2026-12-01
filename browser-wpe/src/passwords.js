// Runs in a world of its own (hs-pw): the page cannot see it. It tells the browser when a page has a password
// field and when one is sent, and fills one when asked.
(function () {
  if (window.top !== window || window.__hsPwLoaded) return;
  window.__hsPwLoaded = true;
  var host = location.hostname.toLowerCase().replace(/^www\./, '');
  function post(o) { try { window.webkit.messageHandlers.hsPw.postMessage(JSON.stringify(o)); } catch (e) {} }
  function shown(el) { return !!(el.offsetParent || el.getClientRects().length); }
  function pwFields() { return Array.prototype.slice.call(document.querySelectorAll('input[type=password]')).filter(shown); }
  function userField(pw) {
    var scope = pw.form || document;
    var all = Array.prototype.slice.call(scope.querySelectorAll('input'));
    for (var i = all.indexOf(pw) - 1; i >= 0; i--) {
      var t = (all[i].type || 'text').toLowerCase();
      if ((t === 'text' || t === 'email' || t === 'tel') && shown(all[i])) return all[i];
    }
    return null;
  }
  var announced = false;
  function announce() {
    if (announced) return;
    if (pwFields().length) { announced = true; post({ t: 'seen', site: host, href: location.href }); }
  }
  announce();
  new MutationObserver(announce).observe(document.documentElement, { childList: true, subtree: true });
  function setv(el, v) {
    var d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value');
    if (d && d.set) d.set.call(el, v); else el.value = v;
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }
  window.__hsFill = function (user, pass) {
    var f = pwFields();
    if (!f.length) return 0;
    var u = userField(f[0]);
    if (u && user) setv(u, user);
    setv(f[0], pass);
    return 1;
  };
  function report(pw) {
    if (!pw.value) return;
    var u = userField(pw);
    post({ t: 'submit', site: host, href: location.href, user: u ? u.value : '', pass: pw.value });
  }
  document.addEventListener('submit', function (e) {
    var pw = e.target && e.target.querySelector && e.target.querySelector('input[type=password]');
    if (pw) report(pw);
  }, true);
  document.addEventListener('click', function (e) {
    var b = e.target.closest && e.target.closest('button,input[type=submit],[role=button]');
    if (!b) return;
    var f = b.form || b.closest('form');
    var pw = f ? f.querySelector('input[type=password]') : null;
    if (pw) report(pw);
  }, true);
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Enter' && e.target && e.target.type === 'password') report(e.target);
  }, true);
})();
