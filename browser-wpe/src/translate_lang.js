// The page's language, as it says (its html lang, else its meta tags); '' when it doesn't.
(() => {
  const pick = s => (s || '').trim().toLowerCase().replace('_', '-').split(/[,;]/)[0];
  let l = pick(document.documentElement.lang);
  if (!l) l = pick(document.querySelector('meta[http-equiv="content-language" i]')?.content);
  if (!l) l = pick(document.querySelector('meta[property="og:locale"]')?.content);
  const text = (document.body?.innerText || '').slice(0, 2000);
  return JSON.stringify({ lang: l, sample: text });
})()
