//! The inspector, drawn here: Elements, Console and Network, on WebKit's inspector protocol (devtools.rs).

use crate::devtools::{self, Client, Ev};
use crate::{quick, Browser};
use futures::StreamExt;
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, Entity, FontWeight, Rgba, ScrollHandle, SharedString};
use hyprshell_gpui_kit::input::{InputEvent, TextInput};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Level {
    Log,
    Info,
    Warn,
    Error,
    Debug,
    Input,
    Output,
}

pub struct ConMsg {
    pub level: Level,
    pub text: String,
    pub loc: String,
    pub count: u32,
}

#[derive(Default, Clone)]
pub struct Req {
    pub id: String,
    pub method: String,
    pub url: String,
    pub kind: String,
    pub status: u32,
    pub mime: String,
    pub size: u64,
    pub start: f64,
    pub end: f64,
    pub failed: String,
    pub req_headers: Vec<(String, String)>,
    pub res_headers: Vec<(String, String)>,
}

#[derive(Default, Clone)]
pub struct Node {
    pub id: i64,
    pub kind: i64,
    pub name: String,
    pub value: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub child_count: i64,
    pub open: bool,
}

pub struct Rule {
    pub selector: String,
    pub origin: String,
    pub props: Vec<(String, String, bool)>,
}

enum Pend {
    Eval,
    Doc,
    Children(i64),
    Styles(i64),
    Computed(i64),
}

pub struct Dt {
    client: Client,
    pub panel: u8,
    pub console: Vec<ConMsg>,
    pub filter: u8,
    pub input: Entity<TextInput>,
    pub history: Vec<String>,
    pub hist_at: usize,
    pub con_scroll: ScrollHandle,
    pub net: Vec<Req>,
    pub net_sel: Option<usize>,
    pub dom: Option<Node>,
    pub sel: Option<i64>,
    pub rules: Vec<Rule>,
    pub computed: Vec<(String, String)>,
    pub style_tab: u8,
    pending: HashMap<u64, Pend>,
    pub closed: bool,
}

impl Dt {
    fn call(&mut self, method: &str, params: Value, p: Option<Pend>) {
        let tag = self.client.call(method, params);
        if let Some(p) = p {
            self.pending.insert(tag, p);
        }
    }

    fn enable(&mut self) {
        self.call("Console.enable", json!({}), None);
        self.call("Runtime.enable", json!({}), None);
        self.call("Network.enable", json!({}), None);
        self.call("CSS.enable", json!({}), None);
        self.call("DOM.getDocument", json!({ "depth": 3 }), Some(Pend::Doc));
    }
}

fn find_mut(n: &mut Node, id: i64) -> Option<&mut Node> {
    if n.id == id {
        return Some(n);
    }
    n.children.iter_mut().find_map(|c| find_mut(c, id))
}

fn node_from(v: &Value) -> Node {
    let attrs: Vec<(String, String)> = v["attributes"]
        .as_array()
        .map(|a| a.chunks(2).filter_map(|c| Some((c.first()?.as_str()?.to_string(), c.get(1)?.as_str().unwrap_or("").to_string()))).collect())
        .unwrap_or_default();
    let children: Vec<Node> = v["children"].as_array().map(|a| a.iter().map(node_from).collect()).unwrap_or_default();
    let kind = v["nodeType"].as_i64().unwrap_or(0);
    Node {
        id: v["nodeId"].as_i64().unwrap_or(0),
        kind,
        name: v["nodeName"].as_str().unwrap_or("").to_string(),
        value: v["nodeValue"].as_str().unwrap_or("").to_string(),
        attrs,
        child_count: v["childNodeCount"].as_i64().unwrap_or(children.len() as i64),
        // The page, the root element and the body start open.
        open: kind == 9 || (kind == 1 && matches!(v["nodeName"].as_str(), Some("HTML") | Some("BODY"))),
        children,
    }
}

/// A value from the page as text: what a console would print for it.
fn fmt_obj(o: &Value, quote: bool) -> String {
    match o["type"].as_str().unwrap_or("") {
        "string" => {
            let s = o["value"].as_str().unwrap_or("");
            if quote { format!("\"{s}\"") } else { s.to_string() }
        }
        "number" | "bigint" => o["description"].as_str().map(str::to_string).unwrap_or_else(|| o["value"].to_string()),
        "boolean" => o["value"].to_string(),
        "undefined" => "undefined".into(),
        _ => {
            if o["subtype"] == "null" {
                return "null".into();
            }
            if let Some(p) = o.get("preview").filter(|p| p.is_object()) {
                let items: Vec<String> = p["properties"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|pr| {
                                let v = match pr["type"].as_str() {
                                    Some("string") => format!("\"{}\"", pr["value"].as_str().unwrap_or("")),
                                    _ => pr["value"].as_str().map(str::to_string).unwrap_or_else(|| pr["value"].to_string()),
                                };
                                if p["subtype"] == "array" { v } else { format!("{}: {v}", pr["name"].as_str().unwrap_or("")) }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let more = if p["overflow"] == true { ", …" } else { "" };
                return if p["subtype"] == "array" {
                    format!("{} [{}{}]", p["description"].as_str().unwrap_or("Array"), items.join(", "), more)
                } else {
                    format!("{} {{{}{}}}", p["description"].as_str().filter(|d| *d != "Object").unwrap_or(""), items.join(", "), more).replace("  ", " ").trim().to_string()
                };
            }
            o["description"].as_str().or(o["className"].as_str()).unwrap_or("Object").to_string()
        }
    }
}

fn level_of(s: &str) -> Level {
    match s {
        "warning" => Level::Warn,
        "error" => Level::Error,
        "info" => Level::Info,
        "debug" => Level::Debug,
        _ => Level::Log,
    }
}

fn headers(v: &Value) -> Vec<(String, String)> {
    v.as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default()
}

impl Browser {
    /// Open the inspector drawn here, on the page that is showing.
    pub fn open_native_inspector(&mut self, socket: String, cx: &mut Context<Self>) {
        let t = self.theme;
        let (client, mut rx) = devtools::connect(crate::inspector_port(), &socket);
        let input = cx.new(|cx| TextInput::new(cx, "Run JavaScript", t.ink, t.ink3, t.accent, 13.0));
        cx.subscribe(&input, |b: &mut Browser, i, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                let text = i.read(cx).text();
                i.update(cx, |i, cx| i.set_text("", cx));
                b.dt_eval(text, cx);
            }
        })
        .detach();
        self.dt = Some(Dt {
            client,
            panel: 1,
            console: vec![],
            filter: 0,
            input,
            history: vec![],
            hist_at: 0,
            con_scroll: ScrollHandle::new(),
            net: vec![],
            net_sel: None,
            dom: None,
            sel: None,
            rules: vec![],
            computed: vec![],
            style_tab: 0,
            pending: HashMap::new(),
            closed: false,
        });
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this.update(cx, |b, cx| b.dt_event(ev, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn close_native_inspector(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.dt.take() {
            d.client.stop();
        }
        cx.notify();
    }

    fn dt_eval(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(d) = self.dt.as_mut() else { return };
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        d.history.push(text.clone());
        d.hist_at = d.history.len();
        d.console.push(ConMsg { level: Level::Input, text: text.clone(), loc: String::new(), count: 1 });
        d.call("Runtime.evaluate", json!({ "expression": text, "objectGroup": "console", "includeCommandLineAPI": true, "doNotPauseOnExceptions": true, "generatePreview": true }), Some(Pend::Eval));
        d.con_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn dt_event(&mut self, ev: Ev, cx: &mut Context<Self>) {
        let Some(d) = self.dt.as_mut() else { return };
        match ev {
            Ev::Open | Ev::Committed => {
                if matches!(ev, Ev::Committed) {
                    d.dom = None;
                    d.sel = None;
                    d.rules.clear();
                    d.computed.clear();
                }
                d.enable();
            }
            Ev::Closed => d.closed = true,
            Ev::Reply { tag, result, error } => {
                let Some(p) = d.pending.remove(&tag) else { return };
                match p {
                    Pend::Eval => {
                        let thrown = result["wasThrown"] == true || error.is_some();
                        let text = match &error {
                            Some(e) => e.clone(),
                            None => fmt_obj(&result["result"], true),
                        };
                        d.console.push(ConMsg { level: if thrown { Level::Error } else { Level::Output }, text, loc: String::new(), count: 1 });
                        d.con_scroll.scroll_to_bottom();
                    }
                    Pend::Doc => {
                        if let Some(root) = result.get("root") {
                            let tree = node_from(root);
                            // Open nodes whose children were not in this answer are asked for.
                            fn need(n: &Node, out: &mut Vec<i64>) {
                                if n.open && n.children.is_empty() && n.child_count > 0 {
                                    out.push(n.id);
                                }
                                for c in &n.children {
                                    need(c, out);
                                }
                            }
                            let mut ids = vec![];
                            need(&tree, &mut ids);
                            d.dom = Some(tree);
                            for id in ids {
                                d.call("DOM.requestChildNodes", json!({ "nodeId": id, "depth": 2 }), Some(Pend::Children(id)));
                            }
                        }
                    }
                    Pend::Children(_) => {}
                    Pend::Styles(id) => {
                        if d.sel == Some(id) {
                            let mut rules = vec![];
                            if let Some(inline) = result.get("inlineStyle").filter(|s| s["cssProperties"].is_array()) {
                                let props = inline["cssProperties"].as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["value"].as_str().unwrap_or("").to_string(), p["status"] != "disabled")).collect::<Vec<_>>();
                                if !props.is_empty() {
                                    rules.push(Rule { selector: "element.style".into(), origin: String::new(), props });
                                }
                            }
                            for r in result["matchedCSSRules"].as_array().into_iter().flatten() {
                                let rule = &r["rule"];
                                let props = rule["style"]["cssProperties"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["value"].as_str().unwrap_or("").to_string(), p["status"] != "inactive" && p["status"] != "disabled")).collect();
                                rules.push(Rule { selector: rule["selectorList"]["text"].as_str().unwrap_or("").to_string(), origin: rule["origin"].as_str().unwrap_or("").to_string(), props });
                            }
                            d.rules = rules;
                        }
                    }
                    Pend::Computed(id) => {
                        if d.sel == Some(id) {
                            d.computed = result["computedStyle"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["value"].as_str().unwrap_or("").to_string())).collect();
                        }
                    }
                }
            }
            Ev::Event { method, params } => match method.as_str() {
                "Console.messageAdded" => {
                    let m = &params["message"];
                    let text = match m["parameters"].as_array().filter(|a| !a.is_empty()) {
                        Some(ps) => ps.iter().enumerate().map(|(i, p)| fmt_obj(p, i > 0 && false)).collect::<Vec<_>>().join(" "),
                        None => m["text"].as_str().unwrap_or("").to_string(),
                    };
                    let url = m["url"].as_str().unwrap_or("");
                    let loc = if url.is_empty() { String::new() } else { format!("{}:{}", url.rsplit('/').next().unwrap_or(url), m["line"].as_i64().unwrap_or(0)) };
                    d.console.push(ConMsg { level: level_of(m["level"].as_str().unwrap_or("log")), text, loc, count: m["repeatCount"].as_u64().unwrap_or(1) as u32 });
                    d.con_scroll.scroll_to_bottom();
                }
                "Console.messagesCleared" => d.console.clear(),
                "Console.messageRepeatCountUpdated" => {
                    if let Some(last) = d.console.last_mut() {
                        last.count = params["count"].as_u64().unwrap_or(1) as u32;
                    }
                }
                "Network.requestWillBeSent" => {
                    if params["type"] == "Document" && params["redirectResponse"].is_null() {
                        d.net.clear();
                        d.net_sel = None;
                    }
                    let r = &params["request"];
                    d.net.push(Req {
                        id: params["requestId"].as_str().unwrap_or("").to_string(),
                        method: r["method"].as_str().unwrap_or("GET").to_string(),
                        url: r["url"].as_str().unwrap_or("").to_string(),
                        kind: params["type"].as_str().unwrap_or("Other").to_string(),
                        start: params["timestamp"].as_f64().unwrap_or(0.0),
                        req_headers: headers(&r["headers"]),
                        ..Default::default()
                    });
                }
                "Network.responseReceived" => {
                    let id = params["requestId"].as_str().unwrap_or("");
                    if let Some(r) = d.net.iter_mut().rev().find(|r| r.id == id) {
                        let resp = &params["response"];
                        r.status = resp["status"].as_u64().unwrap_or(0) as u32;
                        r.mime = resp["mimeType"].as_str().unwrap_or("").to_string();
                        r.res_headers = headers(&resp["headers"]);
                        if let Some(k) = params["type"].as_str() {
                            r.kind = k.to_string();
                        }
                    }
                }
                "Network.dataReceived" => {
                    let id = params["requestId"].as_str().unwrap_or("");
                    if let Some(r) = d.net.iter_mut().rev().find(|r| r.id == id) {
                        r.size += params["encodedDataLength"].as_u64().or(params["dataLength"].as_u64()).unwrap_or(0);
                    }
                }
                "Network.loadingFinished" => {
                    let id = params["requestId"].as_str().unwrap_or("");
                    if let Some(r) = d.net.iter_mut().rev().find(|r| r.id == id) {
                        r.end = params["timestamp"].as_f64().unwrap_or(r.start);
                        if let Some(b) = params["metrics"]["responseBodyBytesReceived"].as_u64().filter(|b| *b > 0) {
                            r.size = b;
                        }
                    }
                }
                "Network.loadingFailed" => {
                    let id = params["requestId"].as_str().unwrap_or("");
                    if let Some(r) = d.net.iter_mut().rev().find(|r| r.id == id) {
                        r.end = params["timestamp"].as_f64().unwrap_or(r.start);
                        r.failed = params["errorText"].as_str().unwrap_or("failed").to_string();
                    }
                }
                "DOM.setChildNodes" => {
                    let pid = params["parentId"].as_i64().unwrap_or(0);
                    let kids: Vec<Node> = params["nodes"].as_array().into_iter().flatten().map(node_from).collect();
                    if let Some(root) = d.dom.as_mut() {
                        if let Some(n) = find_mut(root, pid) {
                            n.child_count = kids.len() as i64;
                            n.children = kids;
                        }
                    }
                }
                "DOM.childNodeCountUpdated" => {
                    let id = params["nodeId"].as_i64().unwrap_or(0);
                    if let Some(n) = d.dom.as_mut().and_then(|r| find_mut(r, id)) {
                        n.child_count = params["childNodeCount"].as_i64().unwrap_or(0);
                    }
                }
                "DOM.childNodeInserted" => {
                    let pid = params["parentNodeId"].as_i64().unwrap_or(0);
                    let prev = params["previousNodeId"].as_i64().unwrap_or(0);
                    let node = node_from(&params["node"]);
                    if let Some(p) = d.dom.as_mut().and_then(|r| find_mut(r, pid)) {
                        let at = if prev == 0 { 0 } else { p.children.iter().position(|c| c.id == prev).map(|i| i + 1).unwrap_or(p.children.len()) };
                        p.children.insert(at.min(p.children.len()), node);
                        p.child_count = p.children.len() as i64;
                    }
                }
                "DOM.childNodeRemoved" => {
                    let pid = params["parentNodeId"].as_i64().unwrap_or(0);
                    let id = params["nodeId"].as_i64().unwrap_or(0);
                    if let Some(p) = d.dom.as_mut().and_then(|r| find_mut(r, pid)) {
                        p.children.retain(|c| c.id != id);
                        p.child_count = p.children.len() as i64;
                    }
                }
                "DOM.attributeModified" => {
                    let id = params["nodeId"].as_i64().unwrap_or(0);
                    let (name, value) = (params["name"].as_str().unwrap_or("").to_string(), params["value"].as_str().unwrap_or("").to_string());
                    if let Some(n) = d.dom.as_mut().and_then(|r| find_mut(r, id)) {
                        match n.attrs.iter_mut().find(|a| a.0 == name) {
                            Some(a) => a.1 = value,
                            None => n.attrs.push((name, value)),
                        }
                    }
                }
                "DOM.attributeRemoved" => {
                    let id = params["nodeId"].as_i64().unwrap_or(0);
                    let name = params["name"].as_str().unwrap_or("").to_string();
                    if let Some(n) = d.dom.as_mut().and_then(|r| find_mut(r, id)) {
                        n.attrs.retain(|a| a.0 != name);
                    }
                }
                "DOM.characterDataModified" => {
                    let id = params["nodeId"].as_i64().unwrap_or(0);
                    if let Some(n) = d.dom.as_mut().and_then(|r| find_mut(r, id)) {
                        n.value = params["characterData"].as_str().unwrap_or("").to_string();
                    }
                }
                "DOM.documentUpdated" => {
                    d.dom = None;
                    d.sel = None;
                    d.call("DOM.getDocument", json!({ "depth": 3 }), Some(Pend::Doc));
                }
                _ => {}
            },
        }
        cx.notify();
    }

    fn dt_select_node(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(d) = self.dt.as_mut() else { return };
        d.sel = Some(id);
        d.rules.clear();
        d.computed.clear();
        d.call("CSS.getMatchedStylesForNode", json!({ "nodeId": id, "includePseudo": false, "includeInherited": false }), Some(Pend::Styles(id)));
        d.call("CSS.getComputedStyleForNode", json!({ "nodeId": id }), Some(Pend::Computed(id)));
        cx.notify();
    }

    fn dt_toggle_node(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(d) = self.dt.as_mut() else { return };
        let mut need = false;
        if let Some(n) = d.dom.as_mut().and_then(|r| find_mut(r, id)) {
            n.open = !n.open;
            need = n.open && n.children.is_empty() && n.child_count > 0;
        }
        if need {
            d.call("DOM.requestChildNodes", json!({ "nodeId": id, "depth": 2 }), Some(Pend::Children(id)));
        }
        cx.notify();
    }

    // ── drawing ──────────────────────────────────────────────────────────

    fn dt_pill(&mut self, id: String, label: &str, on: bool, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(26.0)).px(px(12.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
            .bg(if on { t.sel } else if over { t.hover } else { gpui::rgba(0) })
            .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if on { t.ink } else { t.ink2 })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    pub fn dt_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(d) = self.dt.as_ref() else { return div().into_any_element() };
        let panel = d.panel;
        let counts = (d.console.iter().filter(|m| m.level == Level::Error).count(), d.console.iter().filter(|m| m.level == Level::Warn).count());
        let mut tabs = div().h(px(38.0)).flex_none().px(px(8.0)).flex().items_center().gap(px(2.0)).border_b_1().border_color(t.rule);
        for (i, name) in ["Elements", "Console", "Network"].iter().enumerate() {
            let label = match (i, counts) {
                (1, (e, w)) if e + w > 0 => format!("{name}  {}", e + w),
                _ => name.to_string(),
            };
            let pill = self.dt_pill(format!("dtp{i}"), &label, panel as usize == i, cx, move |b, cx| {
                if let Some(d) = b.dt.as_mut() {
                    d.panel = i as u8;
                }
                cx.notify();
            });
            tabs = tabs.child(pill);
        }
        let body = match panel {
            0 => self.dt_elements(cx),
            1 => self.dt_console(cx),
            _ => self.dt_network(cx),
        };
        let note = self.dt.as_ref().filter(|d| d.closed).map(|_| div().px(px(12.0)).py(px(6.0)).text_size(px(12.0)).text_color(t.ink3).child("The page was closed or replaced. Close the inspector and open it again."));
        div().size_full().flex().flex_col().bg(t.ground).child(tabs).children(note).child(body).into_any_element()
    }

    fn dt_console(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let (msgs, filter, input, scroll) = {
            let d = self.dt.as_ref().unwrap();
            let msgs: Vec<(Level, String, String, u32)> = d
                .console
                .iter()
                .filter(|m| match d.filter {
                    1 => m.level == Level::Error,
                    2 => m.level == Level::Warn,
                    3 => matches!(m.level, Level::Log | Level::Info | Level::Debug),
                    _ => true,
                })
                .map(|m| (m.level, m.text.clone(), m.loc.clone(), m.count))
                .collect();
            (msgs, d.filter, d.input.clone(), d.con_scroll.clone())
        };
        let mut bar = div().h(px(34.0)).flex_none().px(px(8.0)).flex().items_center().gap(px(2.0));
        for (i, name) in ["All", "Errors", "Warnings", "Logs"].iter().enumerate() {
            let pill = self.dt_pill(format!("dtf{i}"), name, filter as usize == i, cx, move |b, cx| {
                if let Some(d) = b.dt.as_mut() {
                    d.filter = i as u8;
                }
                cx.notify();
            });
            bar = bar.child(pill);
        }
        let clear = self.dt_pill("dt_clear".into(), "Clear", false, cx, |b, cx| {
            if let Some(d) = b.dt.as_mut() {
                d.console.clear();
                d.call("Console.clearMessages", json!({}), None);
            }
            cx.notify();
        });
        bar = bar.child(div().flex_1()).child(clear);
        let red = Rgba { r: 0.86, g: 0.27, b: 0.24, a: 1.0 };
        let amber = Rgba { r: 0.90, g: 0.66, b: 0.16, a: 1.0 };
        let mut list = div().id("dt_console").flex_1().min_h_0().overflow_y_scroll().track_scroll(&scroll).flex().flex_col().px(px(6.0)).py(px(4.0));
        for (level, text, loc, count) in msgs {
            let (bg, fg, mark) = match level {
                Level::Error => (gpui::Rgba { a: 0.13, ..red }, red, "✕"),
                Level::Warn => (gpui::Rgba { a: 0.13, ..amber }, amber, "!"),
                Level::Info => (gpui::rgba(0), t.ink, "i"),
                Level::Debug => (gpui::rgba(0), t.ink3, "·"),
                Level::Input => (gpui::rgba(0), t.ink3, "›"),
                Level::Output => (gpui::rgba(0), t.ink, "‹"),
                Level::Log => (gpui::rgba(0), t.ink, " "),
            };
            list = list.child(
                div().w_full().min_h(px(24.0)).px(px(8.0)).py(px(3.0)).rounded(px(7.0)).bg(bg).flex().items_start().gap(px(8.0))
                    .child(div().w(px(12.0)).flex_none().text_size(px(12.0)).font_weight(FontWeight::BOLD).text_color(if matches!(level, Level::Log) { t.ink3 } else { fg }).child(mark))
                    .child(div().flex_1().min_w_0().text_size(px(12.5)).font_family("Noto Sans Mono").text_color(fg).child(text))
                    .children((count > 1).then(|| div().px(px(6.0)).rounded_full().bg(t.sel).text_size(px(11.0)).text_color(t.ink2).child(count.to_string())))
                    .children((!loc.is_empty()).then(|| div().flex_none().text_size(px(11.5)).text_color(t.ink3).child(loc))),
            );
        }
        let prompt = div().h(px(40.0)).flex_none().px(px(12.0)).flex().items_center().gap(px(8.0)).border_t_1().border_color(t.rule)
            .child(div().text_size(px(14.0)).text_color(t.accent).font_weight(FontWeight::BOLD).child("›"))
            .child(div().flex_1().child(input));
        div().flex_1().min_h_0().flex().flex_col().child(bar).child(list).child(prompt).into_any_element()
    }

    fn dt_network(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let (reqs, sel) = {
            let d = self.dt.as_ref().unwrap();
            (d.net.clone(), d.net_sel)
        };
        let t0 = reqs.first().map(|r| r.start).unwrap_or(0.0);
        let head = |label: &str, w: f32| div().w(px(w)).flex_none().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(label.to_string());
        let mut list = div().id("dt_net").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().px(px(6.0));
        for (i, r) in reqs.iter().enumerate() {
            let hid: SharedString = format!("dtn{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let on = sel == Some(i);
            let name = r.url.rsplit('/').find(|s| !s.is_empty()).unwrap_or(&r.url).split('?').next().unwrap_or("").to_string();
            let name = if name.is_empty() { r.url.clone() } else { name };
            let bad = !r.failed.is_empty() || r.status >= 400;
            let status = if !r.failed.is_empty() { "failed".to_string() } else if r.status == 0 { "…".into() } else { r.status.to_string() };
            let ms = if r.end > 0.0 { format!("{:.0} ms", (r.end - r.start) * 1000.0) } else { String::new() };
            let size = if r.size >= 1_000_000 { format!("{:.1} MB", r.size as f64 / 1e6) } else if r.size >= 1000 { format!("{:.0} KB", r.size as f64 / 1e3) } else if r.size > 0 { format!("{} B", r.size) } else { String::new() };
            let _ = t0;
            list = list.child(
                div().id(hid).w_full().h(px(26.0)).px(px(8.0)).rounded(px(7.0)).flex().items_center().cursor(CursorStyle::PointingHand)
                    .bg(if on { t.sel } else if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                        if let Some(d) = b.dt.as_mut() {
                            d.net_sel = if d.net_sel == Some(i) { None } else { Some(i) };
                        }
                        cx.notify();
                    }))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(if bad { Rgba { r: 0.9, g: 0.35, b: 0.3, a: 1.0 } } else { t.ink }).child(name))
                    .child(div().w(px(62.0)).flex_none().text_size(px(12.0)).text_color(t.ink2).child(r.method.clone()))
                    .child(div().w(px(56.0)).flex_none().text_size(px(12.0)).text_color(if bad { Rgba { r: 0.9, g: 0.35, b: 0.3, a: 1.0 } } else { t.ink2 }).child(status))
                    .child(div().w(px(90.0)).flex_none().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(r.kind.clone()))
                    .child(div().w(px(70.0)).flex_none().text_size(px(12.0)).text_color(t.ink3).child(size))
                    .child(div().w(px(66.0)).flex_none().text_size(px(12.0)).text_color(t.ink3).child(ms)),
            );
        }
        let header = div().h(px(26.0)).flex_none().px(px(14.0)).flex().items_center()
            .child(div().flex_1().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child("Name"))
            .child(head("Method", 62.0)).child(head("Status", 56.0)).child(head("Type", 90.0)).child(head("Size", 70.0)).child(head("Time", 66.0));
        let clear = self.dt_pill("dt_netclear".into(), "Clear", false, cx, |b, cx| {
            if let Some(d) = b.dt.as_mut() {
                d.net.clear();
                d.net_sel = None;
            }
            cx.notify();
        });
        let reload = self.dt_pill("dt_netreload".into(), "Reload page", false, cx, |b, cx| {
            if let Some(d) = b.dt.as_mut() {
                d.call("Page.reload", json!({}), None);
            }
            cx.notify();
        });
        let bar = div().h(px(34.0)).flex_none().px(px(8.0)).flex().items_center().gap(px(2.0)).child(div().flex_1().text_size(px(12.0)).text_color(t.ink3).child(format!("{} requests", reqs.len()))).child(reload).child(clear);
        let mut col = div().flex_1().min_h_0().flex().flex_col().child(bar).child(header).child(list);
        if let Some(r) = sel.and_then(|i| reqs.get(i)) {
            let hdr = |title: &str, hs: &[(String, String)]| {
                let mut c = div().flex().flex_col().gap(px(1.0)).child(div().pt(px(6.0)).pb(px(2.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(title.to_uppercase()));
                for (k, v) in hs {
                    c = c.child(div().flex().gap(px(8.0)).text_size(px(12.0)).child(div().w(px(150.0)).flex_none().text_color(t.ink3).child(k.clone())).child(div().flex_1().min_w_0().text_color(t.ink).child(v.clone())));
                }
                c
            };
            col = col.child(
                div().id("dt_netdetail").h(px(190.0)).flex_none().overflow_y_scroll().border_t_1().border_color(t.rule).px(px(14.0)).py(px(8.0)).flex().flex_col()
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(format!("{} {}", r.method, r.url)))
                    .child(div().text_size(px(12.0)).text_color(t.ink3).child(format!("{} · {}", if r.failed.is_empty() { r.status.to_string() } else { r.failed.clone() }, r.mime)))
                    .child(hdr("Response headers", &r.res_headers))
                    .child(hdr("Request headers", &r.req_headers)),
            );
        }
        col.into_any_element()
    }

    fn dt_elements(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let (rows, sel, rules, computed, style_tab) = {
            let d = self.dt.as_ref().unwrap();
            fn walk(n: &Node, depth: usize, out: &mut Vec<(usize, Node)>) {
                let mut shallow = n.clone();
                shallow.children = vec![];
                out.push((depth, shallow));
                if n.open {
                    for c in &n.children {
                        walk(c, depth + 1, out);
                    }
                }
            }
            let mut rows = vec![];
            if let Some(root) = &d.dom {
                // The document node itself is not shown: its children are the top.
                for c in &root.children {
                    walk(c, 0, &mut rows);
                }
            }
            let rules: Vec<(String, String, Vec<(String, String, bool)>)> = d.rules.iter().map(|r| (r.selector.clone(), r.origin.clone(), r.props.clone())).collect();
            (rows, d.sel, rules, d.computed.clone(), d.style_tab)
        };
        let green = Rgba { r: 0.45, g: 0.75, b: 0.55, a: 1.0 };
        let blue = Rgba { r: 0.45, g: 0.65, b: 0.95, a: 1.0 };
        let mut tree = div().id("dt_tree").flex_1().min_w_0().h_full().overflow_y_scroll().flex().flex_col().px(px(6.0)).py(px(6.0));
        for (depth, n) in rows {
            let hid: SharedString = format!("dtr{}", n.id).into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let on = sel == Some(n.id);
            let id = n.id;
            let has_kids = n.child_count > 0 && n.kind == 1;
            let line = match n.kind {
                1 => {
                    let mut spans = div().flex().items_center().flex_wrap().font_family("Noto Sans Mono").text_size(px(12.5)).child(div().text_color(t.ink3).child("<")).child(div().text_color(Rgba { r: 0.85, g: 0.45, b: 0.65, a: 1.0 }).child(n.name.to_lowercase()));
                    for (k, v) in &n.attrs {
                        spans = spans.child(div().pl(px(6.0)).text_color(blue).child(k.clone())).child(div().text_color(t.ink3).child("=")).child(div().text_color(green).child(format!("\"{v}\"")));
                    }
                    spans = spans.child(div().text_color(t.ink3).child(if has_kids && !n.open { ">…</" } else { ">" }));
                    if has_kids && !n.open {
                        spans = spans.child(div().text_color(Rgba { r: 0.85, g: 0.45, b: 0.65, a: 1.0 }).child(n.name.to_lowercase())).child(div().text_color(t.ink3).child(">"));
                    }
                    spans.into_any_element()
                }
                3 => div().font_family("Noto Sans Mono").text_size(px(12.5)).text_color(t.ink).child(n.value.trim().to_string()).into_any_element(),
                8 => div().font_family("Noto Sans Mono").text_size(px(12.5)).text_color(t.ink3).child(format!("<!--{}-->", n.value)).into_any_element(),
                10 => div().font_family("Noto Sans Mono").text_size(px(12.5)).text_color(t.ink3).child(format!("<!DOCTYPE {}>", n.name)).into_any_element(),
                _ => div().text_size(px(12.5)).text_color(t.ink3).child(n.name.clone()).into_any_element(),
            };
            if n.kind == 3 && n.value.trim().is_empty() {
                continue;
            }
            tree = tree.child(
                div().id(hid).w_full().min_h(px(22.0)).pl(px(6.0 + 14.0 * depth as f32)).pr(px(6.0)).rounded(px(6.0)).flex().items_start().gap(px(2.0)).cursor(CursorStyle::PointingHand)
                    .bg(if on { t.sel } else if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.dt_select_node(id, cx)))
                    .child(
                        div().w(px(14.0)).h(px(22.0)).flex_none().flex().items_center().justify_center().text_size(px(10.0)).text_color(t.ink3)
                            .child(if has_kids { if n.open { "▾" } else { "▸" } } else { "" })
                            .id(SharedString::from(format!("dte{id}")))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                                cx.stop_propagation();
                                b.dt_toggle_node(id, cx);
                            })),
                    )
                    .child(div().flex_1().min_w_0().py(px(2.0)).child(line)),
            );
        }
        // The styles of the chosen element.
        let st_tabs = {
            let a = self.dt_pill("dts0".into(), "Styles", style_tab == 0, cx, |b, cx| { if let Some(d) = b.dt.as_mut() { d.style_tab = 0; } cx.notify(); });
            let c = self.dt_pill("dts1".into(), "Computed", style_tab == 1, cx, |b, cx| { if let Some(d) = b.dt.as_mut() { d.style_tab = 1; } cx.notify(); });
            div().h(px(34.0)).flex_none().px(px(8.0)).flex().items_center().gap(px(2.0)).child(a).child(c)
        };
        let mut styles = div().id("dt_styles").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(8.0)).px(px(10.0)).pb(px(10.0));
        if sel.is_none() {
            styles = styles.child(div().pt(px(10.0)).text_size(px(12.5)).text_color(t.ink3).child("Select an element to see its styles."));
        } else if style_tab == 0 {
            for (selector, origin, props) in rules {
                let mut card = div().rounded(px(10.0)).bg(t.dialog).border_1().border_color(t.rule).px(px(10.0)).py(px(8.0)).flex().flex_col().gap(px(1.0))
                    .child(div().flex().child(div().flex_1().font_family("Noto Sans Mono").text_size(px(12.5)).text_color(t.ink).child(format!("{selector} {{"))).children((!origin.is_empty() && origin != "author").then(|| div().text_size(px(11.0)).text_color(t.ink3).child(origin.clone()))));
                for (k, v, active) in props {
                    card = card.child(div().pl(px(14.0)).flex().gap(px(6.0)).font_family("Noto Sans Mono").text_size(px(12.5)).opacity(if active { 1.0 } else { 0.45 })
                        .child(div().text_color(blue).child(format!("{k}:"))).child(div().text_color(t.ink).child(format!("{v};"))));
                }
                styles = styles.child(card.child(div().font_family("Noto Sans Mono").text_size(px(12.5)).text_color(t.ink).child("}")));
            }
        } else {
            for (k, v) in computed {
                styles = styles.child(div().flex().gap(px(8.0)).font_family("Noto Sans Mono").text_size(px(12.0)).child(div().w(px(160.0)).flex_none().text_color(blue).child(k)).child(div().flex_1().min_w_0().text_color(t.ink).child(v)));
            }
        }
        div().flex_1().min_h_0().flex()
            .child(tree)
            .child(div().w(px(340.0)).flex_none().h_full().flex().flex_col().border_l_1().border_color(t.rule).child(st_tabs).child(styles))
            .into_any_element()
    }
}

#[allow(dead_code)]
fn _quiet() {
    let _ = quick(0.0);
}
