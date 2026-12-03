//! The engine's half of translating pages: the hs-tr:// scheme (the translator's files and the
//! language packs on this computer, for the translator's own page only), that hidden page, and the
//! messages between it and the pages being translated.

use super::*;

#[derive(Default)]
pub(super) struct TrState {
    view: Option<wk::WebView>,
    ready: bool,
    queue: Vec<String>,
    /// A batch sent to the translator, and the tab it is for.
    pending: HashMap<(u64, u64), ()>,
    /// The languages each tab is being translated between.
    pairs: HashMap<u64, (String, String)>,
}

const ASSETS: &[(&str, &[u8], &str)] = &[
    ("/host.html", include_bytes!("translate_host.html"), "text/html"),
    ("/translator.js", include_bytes!("../assets/bergamot/translator.js"), "text/javascript"),
    ("/worker/translator-worker.js", include_bytes!("../assets/bergamot/worker/translator-worker.js"), "text/javascript"),
    ("/worker/bergamot-translator-worker.js", include_bytes!("../assets/bergamot/worker/bergamot-translator-worker.js"), "text/javascript"),
    ("/worker/bergamot-translator-worker.wasm", include_bytes!("../assets/bergamot/worker/bergamot-translator-worker.wasm"), "application/wasm"),
];

fn serve(req: &wk::URISchemeRequest, body: Option<(glib::Bytes, &str)>) {
    match body {
        Some((b, ct)) => {
            let len = b.len() as i64;
            let s = gio::MemoryInputStream::from_bytes(&b);
            let resp = wk::URISchemeResponse::new(&s, len);
            resp.set_content_type(ct);
            let hd = soup::MessageHeaders::new(soup::MessageHeadersType::Response);
            // (WebAssembly is only compiled from a response that says it is that.)
            hd.append("Content-Type", ct);
            hd.append("Access-Control-Allow-Origin", "hs-tr://app");
            hd.append("Cross-Origin-Resource-Policy", "same-origin");
            resp.set_http_headers(hd);
            req.finish_with_response(&resp);
        }
        None => req.finish_error(&mut glib::Error::new(gio::IOErrorEnum::NotFound, "not found")),
    }
}

pub(super) fn register(host: &Rc<Host>) {
    if let Some(sm) = host.context.security_manager() {
        sm.register_uri_scheme_as_secure("hs-tr");
        sm.register_uri_scheme_as_cors_enabled("hs-tr");
    }
    let h = Rc::downgrade(host);
    host.context.register_uri_scheme("hs-tr", move |req| {
        // Only the translator's page (and its workers) may read it: a site can't ask which languages
        // are here.
        let Some(h) = h.upgrade() else { return serve(req, None) };
        let mine = h.tr.borrow().view.clone();
        let ok = match (req.web_view(), mine) {
            (Some(v), Some(m)) => v == m,
            _ => false,
        };
        let path = req.path().map(|p| p.to_string()).unwrap_or_default();
        let body = if !ok {
            None
        } else if path == "/registry.json" {
            Some((glib::Bytes::from_owned(crate::translate::local_registry().into_bytes()), "application/json"))
        } else if let Some(rest) = path.strip_prefix("/models/") {
            crate::translate::model_file(rest).map(|b| (glib::Bytes::from_owned(b), "application/octet-stream"))
        } else {
            ASSETS.iter().find(|a| a.0 == path).map(|a| (glib::Bytes::from_static(a.1), a.2))
        };
        serve(req, body);
    });
    // What pages being translated send: their text, how far it got.
    let ucm = host.ucm.clone();
    ucm.register_script_message_handler("hsTr", Some("hs-tr"));
    let h = host.clone();
    ucm.connect_script_message_received(Some("hsTr"), move |_m, value| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&value.to_str()) else { return };
        let Some(tab) = v["tab"].as_u64() else { return };
        if let Some(seq) = v["seq"].as_u64() {
            let Some((from, to)) = h.tr.borrow().pairs.get(&tab).cloned() else { return };
            let texts = serde_json::to_string(&v["texts"]).unwrap_or_else(|_| "[]".into());
            h.tr.borrow_mut().pending.insert((tab << 20 | seq, tab), ());
            let call = format!("hsT({}, {}, {}, {texts})", tab << 20 | seq, serde_json::json!(from), serde_json::json!(to));
            to_translator(&h, call);
        } else if let Some(e) = v["error"].as_str() {
            let _ = h.ev.unbounded_send(Ev::Translated { id: tab, done: 0, total: 0, error: Some(e.to_string()) });
        } else if let (Some(done), Some(total)) = (v["progress"].as_u64(), v["total"].as_u64()) {
            let _ = h.ev.unbounded_send(Ev::Translated { id: tab, done: done as u32, total: total as u32, error: None });
        }
    });
}

/// The translator's page, made when first wanted (and again after a language pack comes or goes).
fn ensure(h: &Rc<Host>) {
    if h.tr.borrow().view.is_some() {
        return;
    }
    let ucm = wk::UserContentManager::new();
    ucm.register_script_message_handler("hsTrHost", None);
    let hw = Rc::downgrade(h);
    ucm.connect_script_message_received(Some("hsTrHost"), move |_m, value| {
        let Some(h) = hw.upgrade() else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&value.to_str()) else { return };
        if v["ready"].as_bool() == Some(true) {
            let q = {
                let mut t = h.tr.borrow_mut();
                t.ready = true;
                std::mem::take(&mut t.queue)
            };
            for c in q {
                to_translator(&h, c);
            }
            return;
        }
        let Some(key) = v["seq"].as_u64() else {
            // The translator itself failed: every page waiting on it is told.
            if let Some(e) = v["error"].as_str() {
                eprintln!("translator: {e}");
                let tabs: Vec<u64> = h.tr.borrow().pairs.keys().copied().collect();
                for id in tabs {
                    let _ = h.ev.unbounded_send(Ev::Translated { id, done: 0, total: 0, error: Some(e.to_string()) });
                }
                h.tr.borrow_mut().pending.clear();
            }
            return;
        };
        let tab = key >> 20;
        let seq = key & ((1 << 20) - 1);
        if h.tr.borrow_mut().pending.remove(&(key, tab)).is_none() {
            return;
        }
        let out = serde_json::to_string(&v["out"]).unwrap_or_else(|_| "null".into());
        let err = v["error"].as_str().map(|e| serde_json::json!(e).to_string()).unwrap_or_else(|| "null".into());
        let view = h.tabs.borrow().get(&tab).map(|t| t.view.clone());
        if let Some(view) = view {
            let js = format!("window.hsTrDone && hsTrDone({seq}, {out}, {err})");
            glib::MainContext::ref_thread_default().spawn_local(async move {
                let _ = view.evaluate_javascript_future(&js, Some("hs-tr"), None).await;
            });
        }
    });
    // A session of its own that keeps nothing and asks the network for nothing.
    let session = wk::NetworkSession::new_ephemeral();
    let st = wk::Settings::new();
    st.set_enable_javascript(true);
    let view = glib::Object::builder::<wk::WebView>()
        .property("network-session", &session)
        .property("web-context", &h.context)
        .property("display", &h.display)
        .property("user-content-manager", &ucm)
        .property("settings", &st)
        .build();
    {
        let mut t = h.tr.borrow_mut();
        t.view = Some(view.clone());
        t.ready = false;
    }
    view.load_uri("hs-tr://app/host.html");
}

fn to_translator(h: &Rc<Host>, call: String) {
    ensure(h);
    let (view, ready) = {
        let t = h.tr.borrow();
        (t.view.clone(), t.ready)
    };
    if !ready {
        h.tr.borrow_mut().queue.push(call);
        return;
    }
    if let Some(v) = view {
        glib::MainContext::ref_thread_default().spawn_local(async move {
            let _ = v.evaluate_javascript_future(&call, None, None).await;
        });
    }
}

pub(super) fn start(h: &Rc<Host>, id: u64, from: String, to: String) {
    h.tr.borrow_mut().pairs.insert(id, (from, to));
    ensure(h);
    let Some(view) = h.tabs.borrow().get(&id).map(|t| t.view.clone()) else { return };
    let js = format!("var HS_TAB = {id};\n{}\nwindow.hsTrRestore && hsTrRestore(); hsTrStart();", include_str!("translate_page.js"));
    glib::MainContext::ref_thread_default().spawn_local(async move {
        if let Err(e) = view.evaluate_javascript_future(&js, Some("hs-tr"), None).await {
            eprintln!("translate: {e}");
        }
    });
}

pub(super) fn stop(h: &Rc<Host>, id: u64) {
    h.tr.borrow_mut().pairs.remove(&id);
    h.tr.borrow_mut().pending.retain(|k, _| k.1 != id);
    let Some(view) = h.tabs.borrow().get(&id).map(|t| t.view.clone()) else { return };
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let _ = view.evaluate_javascript_future("window.hsTrRestore && hsTrRestore()", Some("hs-tr"), None).await;
    });
}

/// The translator's page is made again (it reads which language packs there are as it starts).
pub(super) fn reset(h: &Rc<Host>) {
    let mut t = h.tr.borrow_mut();
    t.view = None;
    t.ready = false;
    t.pending.clear();
}

pub(super) fn page_lang(h: &Rc<Host>, id: u64) {
    let Some(view) = h.tabs.borrow().get(&id).map(|t| t.view.clone()) else { return };
    let tx = h.ev.clone();
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let Ok(v) = view.evaluate_javascript_future(include_str!("translate_lang.js"), Some("hs-tr"), None).await else { return };
        let s = v.to_str().to_string();
        let j: serde_json::Value = serde_json::from_str(&s).unwrap_or_default();
        let _ = tx.unbounded_send(Ev::PageLang { id, lang: j["lang"].as_str().unwrap_or("").to_string(), sample: j["sample"].as_str().unwrap_or("").to_string() });
    });
}
