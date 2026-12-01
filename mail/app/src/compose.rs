//! Writing: a new message, a reply, a forward, or a draft picked up again.
//! From, To / Cc / Bcc with suggestions from the people written to, the
//! subject, the message, attachments; drafts saved as you type, and a send
//! that can be taken back for a few seconds.

use crate::{fmt, Mail, ToastAction};
use gpui::{
    div, prelude::*, px, ClickEvent, Context, CursorStyle, Entity, FontWeight, MouseButton, MouseDownEvent, SharedString, Window,
};
use hyprshell_gpui_kit::{
    icons,
    input::{InputEvent, TextInput},
    textarea::{AreaEvent, TextArea},
    theme::with_alpha,
};
use serde_json::{json, Value};
use std::time::Duration;

pub struct ComposeState {
    pub account: String,
    pub to: Entity<TextInput>,
    pub cc: Entity<TextInput>,
    pub bcc: Entity<TextInput>,
    pub subject: Entity<TextInput>,
    pub body: Entity<TextArea>,
    pub show_cc: bool,
    pub attachments: Vec<(String, String, i64)>,
    pub forward_of: Option<i64>,
    pub forward_parts: Vec<Value>,
    pub in_reply_to: String,
    pub references: Vec<String>,
    pub reply_to_id: Option<i64>,
    pub draft_id: i64,
    pub dirty: bool,
    pub stamp: u64,
    pub sending: bool,
    pub account_menu: bool,
    pub suggest: Vec<Value>,
    pub suggest_for: u8,
    pub asked_no_subject: bool,
    pub title: &'static str,
}

/// What a compose window starts with.
#[derive(Default)]
pub struct Fields {
    pub account: String,
    pub to: Vec<Value>,
    pub cc: Vec<Value>,
    pub bcc: Vec<Value>,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<(String, String, i64)>,
    pub in_reply_to: String,
    pub references: Vec<String>,
    pub reply_to_id: Option<i64>,
    pub forward_of: Option<i64>,
    pub forward_parts: Vec<Value>,
    pub draft_id: i64,
    pub cursor_at_start: bool,
}

fn people(v: &[Value]) -> String {
    v.iter()
        .map(|x| {
            let (n, e) = (x["name"].as_str().unwrap_or(""), x["email"].as_str().unwrap_or(""));
            if n.is_empty() { e.to_string() } else { format!("{n} <{e}>") }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// "Name <a@b>, c@d" back into people.
fn parse_people(s: &str) -> Vec<Value> {
    s.split([',', ';'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            if let (Some(a), Some(b)) = (t.rfind('<'), t.rfind('>')) {
                if a < b {
                    return json!({ "name": t[..a].trim().trim_matches('"'), "email": t[a + 1..b].trim() });
                }
            }
            json!({ "name": "", "email": t })
        })
        .collect()
}

fn valid(e: &str) -> bool {
    let e = e.trim();
    match e.split_once('@') {
        Some((l, d)) => !l.is_empty() && d.contains('.') && !d.ends_with('.') && !e.contains(char::is_whitespace),
        None => false,
    }
}

/// Plain text to the HTML part sent beside it: escaped, quotes as quotes, links as links.
fn to_html(text: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (mut out, mut depth) = (String::new(), 0usize);
    for l in text.split('\n') {
        let mut rest = l;
        let mut d = 0;
        while let Some(r) = rest.strip_prefix('>') {
            d += 1;
            rest = r.strip_prefix(' ').unwrap_or(r);
        }
        while depth < d {
            out.push_str(r#"<blockquote style="margin:0 0 0 .8ex;border-left:2px solid #ccc;padding-left:1ex">"#);
            depth += 1;
        }
        while depth > d {
            out.push_str("</blockquote>");
            depth -= 1;
        }
        let mut line = String::new();
        for (i, word) in esc(rest).split(' ').enumerate() {
            if i > 0 {
                line.push(' ');
            }
            if word.starts_with("http://") || word.starts_with("https://") {
                line.push_str(&format!(r#"<a href="{word}">{word}</a>"#));
            } else {
                line.push_str(word);
            }
        }
        out.push_str(&line);
        out.push_str("<br>");
    }
    while depth > 0 {
        out.push_str("</blockquote>");
        depth -= 1;
    }
    format!(r#"<div style="font-family:sans-serif;font-size:14px">{out}</div>"#)
}

impl Mail {
    fn account_by_id(&self, id: &str) -> Option<&Value> {
        self.accounts.iter().find(|a| a["id"].as_str() == Some(id))
    }

    fn signature_for(&self, id: &str) -> String {
        match self.account_by_id(id).and_then(|a| a["signature"].as_str()).filter(|s| !s.is_empty()) {
            Some(s) => format!("\n\n-- \n{s}"),
            None => String::new(),
        }
    }

    fn default_account(&self) -> String {
        if !self.place.account.is_empty() {
            return self.place.account.clone();
        }
        self.accounts.first().and_then(|a| a["id"].as_str()).unwrap_or("").to_string()
    }

    // ── starting ─────────────────────────────────────────────────────────
    pub fn open_compose(&mut self, mut f: Fields, title: &'static str, cx: &mut Context<Self>) {
        if f.account.is_empty() {
            f.account = self.default_account();
        }
        let t = self.theme;
        let mk = |cx: &mut Context<Self>, ph: &str| cx.new(|cx| TextInput::new(cx, ph, t.ink, t.ink3, t.accent, 14.0));
        let (to, cc, bcc, subject) = (mk(cx, ""), mk(cx, ""), mk(cx, ""), mk(cx, ""));
        let body = cx.new(|cx| TextArea::new(cx, "Write your message", t.ink, t.ink3, t.accent, 14.5));
        to.update(cx, |i, cx| i.set_text(&people(&f.to), cx));
        cc.update(cx, |i, cx| i.set_text(&people(&f.cc), cx));
        bcc.update(cx, |i, cx| i.set_text(&people(&f.bcc), cx));
        subject.update(cx, |i, cx| i.set_text(&f.subject, cx));
        body.update(cx, |b, cx| b.set_text(&f.body, if f.cursor_at_start { Some(0) } else { None }, cx));
        // What changes in them is a draft to keep, and who is being written to
        // brings up suggestions.
        for (n, input) in [(1u8, &to), (2, &cc), (3, &bcc)] {
            cx.subscribe(input, move |m: &mut Mail, _i, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    m.compose_changed(cx);
                    m.ask_suggestions(n, cx);
                }
                // Enter takes the first suggestion, or goes on to the next box.
                InputEvent::Enter => {
                    // A finished address is kept as it is; a half-typed one takes the top suggestion.
                    let typed = m.compose.as_ref().map(|c| match n { 1 => c.to.clone(), 2 => c.cc.clone(), _ => c.bcc.clone() }).map(|i| i.read(cx).text()).unwrap_or_default();
                    let last = typed.rsplit([',', ';']).next().unwrap_or("").trim().to_string();
                    let finished = valid(&last) || (last.contains('<') && last.ends_with('>'));
                    let first = m.compose.as_ref().filter(|c| c.suggest_for == n && !finished).and_then(|c| c.suggest.first().cloned());
                    match first {
                        Some(who) => m.take_suggestion(n, who, cx),
                        None => {
                            if let Some(c) = &mut m.compose {
                                c.suggest.clear();
                            }
                            m.focus_request = Some(match n {
                                1 if m.compose.as_ref().is_some_and(|c| c.show_cc) => crate::Focus::Cc,
                                2 => crate::Focus::Bcc,
                                _ => crate::Focus::Subject,
                            });
                            cx.notify();
                        }
                    }
                }
            })
            .detach();
        }
        cx.subscribe(&subject, |m: &mut Mail, _i, ev: &InputEvent, cx| match ev {
            InputEvent::Change => m.compose_changed(cx),
            InputEvent::Enter => m.focus_request = Some(crate::Focus::Body),
        })
        .detach();
        cx.subscribe(&body, |m: &mut Mail, _i, ev: &AreaEvent, cx| {
            let AreaEvent::Change = ev;
            m.compose_changed(cx);
        })
        .detach();
        let empty_to = f.to.is_empty() && f.cc.is_empty();
        self.compose = Some(ComposeState {
            account: f.account,
            to,
            cc,
            bcc,
            subject,
            body,
            show_cc: !f.cc.is_empty() || !f.bcc.is_empty(),
            attachments: f.attachments,
            forward_of: f.forward_of,
            forward_parts: f.forward_parts,
            in_reply_to: f.in_reply_to,
            references: f.references,
            reply_to_id: f.reply_to_id,
            draft_id: f.draft_id,
            dirty: false,
            stamp: 0,
            sending: false,
            account_menu: false,
            suggest: vec![],
            suggest_for: 0,
            asked_no_subject: false,
            title,
        });
        self.open = if self.compose.is_some() { self.open } else { None };
        self.focus_request = Some(if empty_to { crate::Focus::To } else { crate::Focus::Body });
        cx.notify();
    }

    pub fn new_message(&mut self, cx: &mut Context<Self>) {
        let acct = self.default_account();
        let body = self.signature_for(&acct);
        self.open_compose(Fields { account: acct, body, cursor_at_start: true, ..Default::default() }, "New message", cx);
    }

    /// The message open in the reader, whole, for a reply or a forward.
    fn current_message(&self) -> Option<Value> {
        let id = self.thread.last().and_then(|m| m["id"].as_i64())?;
        self.bodies.get(&id).cloned()
    }

    fn quoted(&self, b: &Value) -> String {
        let who = b["from"].as_array().and_then(|a| a.first()).map(|x| x["name"].as_str().filter(|s| !s.is_empty()).or(x["email"].as_str()).unwrap_or("").to_string()).unwrap_or_default();
        let when = fmt::long_date(b["date"].as_i64().unwrap_or(0), self.tz);
        let text = self.body_text(b);
        format!("\n\nOn {when}, {who} wrote:\n{}", text.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n"))
    }

    pub fn reply(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(b) = self.current_message() else { return };
        let account = b["summary"]["account"].as_str().unwrap_or("").to_string();
        let me = self.account_by_id(&account).and_then(|a| a["email"].as_str()).unwrap_or("").to_lowercase();
        let arr = |k: &str| b[k].as_array().cloned().unwrap_or_default();
        let from = if !arr("replyTo").is_empty() { arr("replyTo") } else { arr("from") };
        let mut to: Vec<Value> = from.into_iter().filter(|x| x["email"].as_str().unwrap_or("").to_lowercase() != me).collect();
        if to.is_empty() {
            to = arr("to");
        }
        let mut cc: Vec<Value> = vec![];
        if all {
            let mut seen: Vec<String> = to.iter().map(|x| x["email"].as_str().unwrap_or("").to_lowercase()).collect();
            seen.push(me);
            for x in arr("to").into_iter().chain(arr("cc")) {
                let k = x["email"].as_str().unwrap_or("").to_lowercase();
                if !seen.contains(&k) {
                    seen.push(k);
                    cc.push(x);
                }
            }
        }
        let subject = prefixed("Re", b["subject"].as_str().unwrap_or(""));
        let msgid = b["msgid"].as_str().unwrap_or("").to_string();
        let mut refs: Vec<String> = b["references"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        if !msgid.is_empty() {
            refs.push(msgid.clone());
        }
        let body = format!("{}{}", self.signature_for(&account), self.quoted(&b));
        self.open_compose(
            Fields { account, to, cc, subject, body, in_reply_to: msgid, references: refs, reply_to_id: b["id"].as_i64(), cursor_at_start: true, ..Default::default() },
            "Reply",
            cx,
        );
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.current_message() else { return };
        let account = b["summary"]["account"].as_str().unwrap_or("").to_string();
        let who = b["from"].as_array().map(|a| a.iter().map(|x| format!("{}<{}>", x["name"].as_str().filter(|s| !s.is_empty()).map(|n| format!("{n} ")).unwrap_or_default(), x["email"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        let to = b["to"].as_array().map(|a| a.iter().filter_map(|x| x["email"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        let head = format!(
            "\n\n---------- Forwarded message ----------\nFrom: {who}\nDate: {}\nSubject: {}\nTo: {to}\n\n{}",
            fmt::long_date(b["date"].as_i64().unwrap_or(0), self.tz),
            b["subject"].as_str().unwrap_or(""),
            self.body_text(&b)
        );
        let body = format!("{}{}", self.signature_for(&account), head);
        let parts = b["attachments"].as_array().cloned().unwrap_or_default();
        self.open_compose(
            Fields { account, subject: prefixed("Fwd", b["subject"].as_str().unwrap_or("")), body, forward_of: b["id"].as_i64(), forward_parts: parts, cursor_at_start: true, ..Default::default() },
            "Forward",
            cx,
        );
    }

    /// A saved draft, picked up again.
    pub fn open_draft(&mut self, d: &Value, cx: &mut Context<Self>) {
        let p = &d["draft"];
        let list = |k: &str| p[k].as_array().cloned().unwrap_or_default();
        let atts: Vec<(String, String, i64)> = list("attachments").iter().map(|a| (a["path"].as_str().unwrap_or("").to_string(), a["name"].as_str().unwrap_or("").to_string(), a["size"].as_i64().unwrap_or(0))).collect();
        self.open_compose(
            Fields {
                account: p["account"].as_str().unwrap_or("").to_string(),
                to: list("to"),
                cc: list("cc"),
                bcc: list("bcc"),
                subject: p["subject"].as_str().unwrap_or("").to_string(),
                body: p["body"].as_str().unwrap_or("").to_string(),
                attachments: atts,
                in_reply_to: p["inReplyTo"].as_str().unwrap_or("").to_string(),
                references: p["references"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                reply_to_id: p["replyToId"].as_i64(),
                forward_of: p["forwardOf"].as_i64(),
                forward_parts: list("forwardParts"),
                draft_id: d["id"].as_i64().unwrap_or(0),
                cursor_at_start: false,
            },
            "Draft",
            cx,
        );
    }

    /// A queued message taken back out of the outbox into the editor.
    pub fn compose_from_request(&mut self, r: &Value, cx: &mut Context<Self>) {
        let list = |k: &str| match &r[k] {
            Value::Array(a) => a.clone(),
            Value::String(s) => parse_people(s),
            _ => vec![],
        };
        let atts: Vec<(String, String, i64)> = r["attachments"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str()).map(|p| (p.to_string(), p.rsplit('/').next().unwrap_or(p).to_string(), std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0))).collect())
            .unwrap_or_default();
        self.open_compose(
            Fields {
                account: r["account"].as_str().unwrap_or("").to_string(),
                to: list("to"),
                cc: list("cc"),
                bcc: list("bcc"),
                subject: r["subject"].as_str().unwrap_or("").to_string(),
                body: r["text"].as_str().unwrap_or("").to_string(),
                attachments: atts,
                in_reply_to: r["inReplyTo"].as_str().unwrap_or("").to_string(),
                references: r["references"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                reply_to_id: r["replyToId"].as_i64(),
                draft_id: r["draftId"].as_i64().unwrap_or(0),
                ..Default::default()
            },
            "New message",
            cx,
        );
    }

    // ── what is typed ────────────────────────────────────────────────────
    fn compose_changed(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &mut self.compose else { return };
        c.dirty = true;
        c.stamp += 1;
        let s = c.stamp;
        // Kept as a draft a few seconds after the last keystroke.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |m, cx| {
                if m.compose.as_ref().is_some_and(|c| c.stamp == s && c.dirty) {
                    m.save_draft(cx, |_, _| {});
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn ask_suggestions(&mut self, which: u8, cx: &mut Context<Self>) {
        let Some(c) = &self.compose else { return };
        let input = match which {
            1 => &c.to,
            2 => &c.cc,
            _ => &c.bcc,
        };
        let text = input.read(cx).text();
        let last = text.rsplit([',', ';']).next().unwrap_or("").trim().to_string();
        if last.len() < 2 {
            if let Some(c) = &mut self.compose {
                c.suggest.clear();
            }
            cx.notify();
            return;
        }
        self.call("contacts.search", json!({ "q": last }), cx, move |m, a, cx| {
            if let (Ok(Value::Array(v)), Some(c)) = (a, &mut m.compose) {
                c.suggest = v;
                c.suggest_for = which;
                cx.notify();
            }
        });
    }

    fn take_suggestion(&mut self, which: u8, who: Value, cx: &mut Context<Self>) {
        let Some(c) = &mut self.compose else { return };
        let input = match which {
            1 => c.to.clone(),
            2 => c.cc.clone(),
            _ => c.bcc.clone(),
        };
        c.suggest.clear();
        let text = input.read(cx).text();
        let head = match text.rfind([',', ';']) {
            Some(p) => format!("{}, ", text[..p].trim_end()),
            None => String::new(),
        };
        let one = people(&[who]);
        input.update(cx, |i, cx| i.set_text(&format!("{head}{one}, "), cx));
        self.focus_request = Some(match which {
            1 => crate::Focus::To,
            2 => crate::Focus::Cc,
            _ => crate::Focus::Bcc,
        });
        cx.notify();
    }

    // ── the request, drafts, sending ─────────────────────────────────────
    fn compose_request(&self, cx: &Context<Self>) -> Option<Value> {
        let c = self.compose.as_ref()?;
        let text = c.body.read(cx).text();
        let mut req = json!({
            "account": c.account,
            "to": parse_people(&c.to.read(cx).text()),
            "cc": parse_people(&c.cc.read(cx).text()),
            "bcc": parse_people(&c.bcc.read(cx).text()),
            "subject": c.subject.read(cx).text(),
            "text": text,
            "html": to_html(&text),
            "attachments": c.attachments.iter().map(|a| a.0.clone()).collect::<Vec<_>>(),
            "inReplyTo": c.in_reply_to,
            "references": c.references,
        });
        let o = req.as_object_mut()?;
        if !c.forward_parts.is_empty() {
            if let Some(f) = c.forward_of {
                o.insert("forwardOf".into(), json!(f));
            }
            o.insert("forwardParts".into(), json!(c.forward_parts.iter().filter_map(|p| p["index"].as_i64()).collect::<Vec<_>>()));
        }
        if let Some(r) = c.reply_to_id {
            o.insert("replyToId".into(), json!(r));
        }
        if c.draft_id > 0 {
            o.insert("draftId".into(), json!(c.draft_id));
        }
        Some(req)
    }

    fn compose_draft(&self, cx: &Context<Self>) -> Option<Value> {
        let c = self.compose.as_ref()?;
        Some(json!({
            "account": c.account,
            "to": parse_people(&c.to.read(cx).text()),
            "cc": parse_people(&c.cc.read(cx).text()),
            "bcc": parse_people(&c.bcc.read(cx).text()),
            "subject": c.subject.read(cx).text(),
            "body": c.body.read(cx).text(),
            "attachments": c.attachments.iter().map(|a| json!({ "path": a.0, "name": a.1, "size": a.2 })).collect::<Vec<_>>(),
            "inReplyTo": c.in_reply_to,
            "references": c.references,
            "replyToId": c.reply_to_id,
            "forwardOf": c.forward_of,
            "forwardParts": c.forward_parts,
        }))
    }

    pub fn save_draft(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Mail, &mut Context<Mail>) + 'static) {
        let Some(draft) = self.compose_draft(cx) else { return };
        let id = self.compose.as_ref().map(|c| c.draft_id).unwrap_or(0);
        let mut args = json!({ "draft": draft });
        if id > 0 {
            args["id"] = json!(id);
        }
        self.call("drafts.save", args, cx, move |m, a, cx| {
            if let (Ok(v), Some(c)) = (&a, &mut m.compose) {
                c.draft_id = v.as_i64().unwrap_or(c.draft_id);
                c.dirty = false;
            }
            then(m, cx);
            cx.notify();
        });
    }

    fn has_content(&self, cx: &Context<Self>) -> bool {
        self.compose.as_ref().is_some_and(|c| !c.subject.read(cx).text().trim().is_empty() || !c.body.read(cx).text().trim().is_empty() || !c.to.read(cx).text().trim().is_empty() || !c.attachments.is_empty())
    }

    /// Leaves the editor, keeping what was written as a draft.
    pub fn close_compose(&mut self, cx: &mut Context<Self>) {
        if self.compose.is_none() {
            return;
        }
        if self.compose.as_ref().is_some_and(|c| c.dirty) && self.has_content(cx) {
            self.save_draft(cx, |m, cx| {
                m.compose = None;
                cx.notify();
            });
        } else {
            self.compose = None;
        }
        cx.notify();
    }

    pub fn discard_compose(&mut self, cx: &mut Context<Self>) {
        let id = self.compose.as_ref().map(|c| c.draft_id).unwrap_or(0);
        if id > 0 {
            self.call("drafts.delete", json!({ "id": id }), cx, |_, _, _| {});
        }
        self.compose = None;
        self.say("Discarded", cx);
        cx.notify();
    }

    fn problems(&self, req: &Value) -> Option<String> {
        let mut all: Vec<Value> = vec![];
        for k in ["to", "cc", "bcc"] {
            all.extend(req[k].as_array().cloned().unwrap_or_default());
        }
        if all.is_empty() {
            return Some("Add someone to send it to".into());
        }
        if let Some(bad) = all.iter().find(|p| !valid(p["email"].as_str().unwrap_or(""))) {
            return Some(format!("“{}” is not an email address", bad["email"].as_str().unwrap_or("")));
        }
        if req["account"].as_str().unwrap_or("").is_empty() {
            return Some("Add an account to send from".into());
        }
        None
    }

    pub fn send_compose(&mut self, cx: &mut Context<Self>) {
        let Some(mut req) = self.compose_request(cx) else { return };
        if let Some(p) = self.problems(&req) {
            self.say(&p, cx);
            return;
        }
        let no_subject = req["subject"].as_str().unwrap_or("").trim().is_empty();
        if no_subject && !self.compose.as_ref().is_some_and(|c| c.asked_no_subject) {
            if let Some(c) = &mut self.compose {
                c.asked_no_subject = true;
            }
            self.say("No subject: press Send again to send it anyway", cx);
            return;
        }
        let undo = self.settings["undoSend"].as_i64().unwrap_or(5);
        if undo > 0 {
            req["sendAt"] = json!(crate::now() + undo);
        }
        if let Some(c) = &mut self.compose {
            c.sending = true;
        }
        let sent = req.clone();
        self.call("send", req, cx, move |m, a, cx| {
            if let Some(c) = &mut m.compose {
                c.sending = false;
            }
            match a {
                Err(e) => m.say(&e, cx),
                Ok(r) => {
                    m.compose = None;
                    match r["queued"].as_i64() {
                        Some(id) => m.say_with("Sending…", Some(ToastAction::Undo(id)), cx),
                        None => m.say("Sent", cx),
                    }
                    let _ = sent;
                }
            }
            cx.notify();
        });
    }

    /// Queue the message for a later time; it can be cancelled from Outbox.
    pub fn send_later(&mut self, at: i64, cx: &mut Context<Self>) {
        let Some(mut req) = self.compose_request(cx) else { return };
        if let Some(p) = self.problems(&req) {
            self.say(&p, cx);
            return;
        }
        req["sendAt"] = json!(at);
        let when = format!("{}, {}", crate::fmt::short_date(at, self.tz), crate::fmt::clock(at, self.tz));
        self.call("send", req, cx, move |m, a, cx| {
            match a {
                Err(e) => m.say(&e, cx),
                Ok(r) => {
                    m.compose = None;
                    let act = r["queued"].as_i64().map(ToastAction::Cancel);
                    m.say_with(&format!("Will send {when}"), act, cx);
                }
            }
            cx.notify();
        });
    }

    /// Fill the subject (if empty) and put the template's text at the cursor.
    pub fn insert_template(&mut self, tp: &Value, cx: &mut Context<Self>) {
        let Some(c) = &self.compose else { return };
        let subj = tp["subject"].as_str().unwrap_or("").to_string();
        if !subj.is_empty() && c.subject.read(cx).text().trim().is_empty() {
            c.subject.update(cx, |i, cx| i.set_text(&subj, cx));
        }
        let body = tp["body"].as_str().unwrap_or("").to_string();
        c.body.update(cx, |b, cx| b.insert(&body, cx));
        self.focus_request = Some(crate::Focus::Body);
        cx.notify();
    }

    pub fn attach_files(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let out = cx.background_executor().spawn(async { std::process::Command::new("hyprshell-files").arg("--pick").arg("--multiple").output().ok() }).await;
            let Some(o) = out.filter(|o| o.status.success()) else { return };
            let paths: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
            let _ = this.update(cx, |m, cx| {
                if let Some(c) = &mut m.compose {
                    for p in paths {
                        let name = p.rsplit('/').next().unwrap_or(&p).to_string();
                        let size = std::fs::metadata(&p).map(|x| x.len() as i64).unwrap_or(0);
                        if !c.attachments.iter().any(|a| a.0 == p) {
                            c.attachments.push((p, name, size));
                        }
                    }
                    c.dirty = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── the view ─────────────────────────────────────────────────────────
    pub fn compose_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(c) = &self.compose else { return div().into_any_element() };
        let (account, title, sending, draft_saved) = (c.account.clone(), c.title, c.sending, c.draft_id > 0 && !c.dirty);
        let show_cc = c.show_cc;
        let atts = c.attachments.clone();
        let fwd: Vec<Value> = c.forward_parts.clone();
        let menu_open = c.account_menu;
        let (to, cc, bcc, subject, body) = (c.to.clone(), c.cc.clone(), c.bcc.clone(), c.subject.clone(), c.body.clone());
        let (suggest, suggest_for) = (c.suggest.clone(), c.suggest_for);
        let from_label = self.account_by_id(&account).map(|a| format!("{} <{}>", a["displayName"].as_str().filter(|s| !s.is_empty()).or(a["name"].as_str()).unwrap_or(""), a["email"].as_str().unwrap_or(""))).unwrap_or_else(|| "No account".into());
        let accounts = self.accounts.clone();

        let label = |s: &str| div().w(px(64.0)).flex_none().text_size(px(13.0)).text_color(t.ink3).child(s.to_string());
        let row = |l: &str, el: gpui::AnyElement| div().min_h(px(40.0)).flex().items_center().px(px(24.0)).gap(px(8.0)).border_b_1().border_color(t.rule).child(label(l)).child(el);
        let field = |e: &Entity<TextInput>| div().flex_1().min_w_0().child(e.clone()).into_any_element();

        let over_send = self.hov("c_send");
        let send_btn = div().id("c_send").h(px(34.0)).px(px(18.0)).rounded_full().flex().items_center().gap(px(8.0)).cursor(CursorStyle::PointingHand)
            .bg(if sending { with_alpha(t.accent, 0.5) } else if over_send { crate::theme_mix(t.accent) } else { t.accent })
            .text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent)
            .on_hover(cx.listener(|m, h: &bool, _w, cx| {
                if *h { m.hovered = Some("c_send".into()) } else if m.hov("c_send") { m.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(|m, _e: &ClickEvent, _w, cx| m.send_compose(cx)))
            .child(icons::icon("upload", 16.0, t.on_accent, t.on_accent, true, false))
            .child(if sending { "Sending…" } else { "Send" });

        let header = div().h(px(56.0)).flex_none().px(px(24.0)).flex().items_center().gap(px(10.0)).border_b_1().border_color(t.rule)
            .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(title))
            .children((self.win_w >= 640.0).then(|| div().text_size(px(11.5)).text_color(t.ink3).child(if draft_saved { "Draft saved" } else { "" })))
            .child(div().flex_1())
            .child(self.tool("c_tpl", "stickyNote", false, self.menu == 1, cx, |m, _w, cx| { m.menu = if m.menu == 1 { 0 } else { 1 }; cx.notify(); }))
            .child(self.tool("c_later", "timer", false, self.menu == 2, cx, |m, _w, cx| { m.menu = if m.menu == 2 { 0 } else { 2 }; cx.notify(); }))
            .child(self.tool("c_attach", "file", false, false, cx, |m, _w, cx| m.attach_files(cx)))
            .child(self.tool("c_discard", "trash", false, false, cx, |m, _w, cx| m.discard_compose(cx)))
            .child(self.tool("c_close", "x", false, false, cx, |m, _w, cx| m.close_compose(cx)))
            .child(div().w(px(6.0)))
            .child(send_btn);

        // From: the account, with a small menu when there are several.
        let from_el = {
            let over = self.hov("c_from");
            let mut d = div().flex_1().min_w_0().relative().child(
                div().id("c_from").h(px(30.0)).px(px(10.0)).rounded(px(t.r_sm)).bg(if over || menu_open { t.hover } else { gpui::rgba(0) }).flex().items_center().gap(px(8.0))
                    .text_size(px(14.0)).text_color(t.ink).cursor(if accounts.len() > 1 { CursorStyle::PointingHand } else { CursorStyle::Arrow })
                    .on_hover(cx.listener(|m, h: &bool, _w, cx| {
                        if *h { m.hovered = Some("c_from".into()) } else if m.hov("c_from") { m.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|m, _e: &ClickEvent, _w, cx| {
                        if m.accounts.len() > 1 {
                            if let Some(c) = &mut m.compose {
                                c.account_menu = !c.account_menu;
                            }
                        }
                        cx.notify();
                    }))
                    .child(from_label.clone())
                    .children((accounts.len() > 1).then(|| icons::icon("chevronDown", 14.0, t.ink3, t.ink3, true, false))),
            );
            if menu_open {
                let mut menu = div().absolute().top(px(34.0)).left_0().w(px(360.0)).rounded(px(t.r_sm + 2.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(4.0)).flex().flex_col();
                for a in &accounts {
                    let id = a["id"].as_str().unwrap_or("").to_string();
                    let lbl = format!("{} <{}>", a["displayName"].as_str().filter(|s| !s.is_empty()).or(a["name"].as_str()).unwrap_or(""), a["email"].as_str().unwrap_or(""));
                    let sel = id == account;
                    let hid = format!("c_acct_{id}");
                    let hid2 = hid.clone();
                    menu = menu.child(
                        div().id(SharedString::from(hid.clone())).h(px(32.0)).px(px(10.0)).rounded(px(t.r_sm)).flex().items_center().text_size(px(13.0)).text_color(t.ink)
                            .bg(if self.hov(&hid) || sel { t.hover } else { gpui::rgba(0) }).cursor(CursorStyle::PointingHand)
                            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                                if *h { m.hovered = Some(hid2.clone()) } else if m.hovered.as_deref() == Some(hid2.as_str()) { m.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| {
                                if let Some(c) = &mut m.compose {
                                    c.account = id.clone();
                                    c.account_menu = false;
                                    c.dirty = true;
                                }
                                cx.notify();
                            }))
                            .child(lbl),
                    );
                }
                d = d.child(menu);
            }
            d.into_any_element()
        };

        // The people being written to, and who the suggestions are for.
        let suggestions = |which: u8, cx: &mut Context<Self>| -> gpui::AnyElement {
            if suggest.is_empty() || suggest_for != which {
                return div().into_any_element();
            }
            let mut col = div().absolute().top(px(40.0)).left(px(96.0)).w(px(420.0)).rounded(px(t.r_sm + 2.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(4.0)).flex().flex_col().occlude();
            for (i, s) in suggest.iter().take(6).enumerate() {
                let (n, e) = (s["name"].as_str().unwrap_or("").to_string(), s["email"].as_str().unwrap_or("").to_string());
                let who = s.clone();
                let hid = format!("c_sug{which}_{i}");
                let hid2 = hid.clone();
                col = col.child(
                    div().id(SharedString::from(hid.clone())).h(px(34.0)).px(px(10.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
                        .bg(if self.hov(&hid) { t.hover } else { gpui::rgba(0) })
                        .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                            if *h { m.hovered = Some(hid2.clone()) } else if m.hovered.as_deref() == Some(hid2.as_str()) { m.hovered = None }
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |m, _e: &MouseDownEvent, _w, cx| {
                            m.take_suggestion(which, who.clone(), cx);
                            cx.stop_propagation();
                        }))
                        .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(if n.is_empty() { e.clone() } else { n.clone() }))
                        .child(div().text_size(px(12.0)).text_color(t.ink3).child(if n.is_empty() { String::new() } else { e })),
                );
            }
            col.into_any_element()
        };

        let cc_toggle = div().id("c_cc").text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if self.hov("c_cc") { t.accent } else { t.ink3 }).cursor(CursorStyle::PointingHand)
            .on_hover(cx.listener(|m, h: &bool, _w, cx| {
                if *h { m.hovered = Some("c_cc".into()) } else if m.hov("c_cc") { m.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(|m, _e: &ClickEvent, _w, cx| {
                if let Some(c) = &mut m.compose {
                    c.show_cc = !c.show_cc;
                }
                cx.notify();
            }))
            .child(if show_cc { "Hide Cc/Bcc" } else { "Cc/Bcc" });

        let mut fields = div().flex_none().flex().flex_col().relative()
            .child(row("From", from_el))
            .child(row("To", field(&to)).relative().child(cc_toggle).child(suggestions(1, cx)));
        if show_cc {
            fields = fields.child(row("Cc", field(&cc)).relative().child(suggestions(2, cx))).child(row("Bcc", field(&bcc)).relative().child(suggestions(3, cx)));
        }
        fields = fields.child(row("Subject", field(&subject)));

        let mut chips = div().flex_none().px(px(24.0)).py(px(8.0)).flex().flex_wrap().gap(px(8.0));
        let any_chip = !atts.is_empty() || !fwd.is_empty();
        for p in &fwd {
            chips = chips.child(
                div().h(px(32.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).flex().items_center().gap(px(8.0)).text_size(px(12.5)).text_color(t.ink)
                    .child(icons::icon("file", 15.0, t.ink2, t.accent, false, false))
                    .child(p["name"].as_str().unwrap_or("attachment").to_string())
                    .child(div().text_size(px(11.5)).text_color(t.ink3).child(fmt::size(p["size"].as_i64().unwrap_or(0)))),
            );
        }
        for (i, (_path, name, size)) in atts.iter().enumerate() {
            let hid = format!("c_rm{i}");
            let hid2 = hid.clone();
            chips = chips.child(
                div().id(SharedString::from(hid.clone())).h(px(32.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).flex().items_center().gap(px(8.0)).text_size(px(12.5)).text_color(t.ink)
                    .child(icons::icon("file", 15.0, t.ink2, t.accent, false, false))
                    .child(name.clone())
                    .child(div().text_size(px(11.5)).text_color(t.ink3).child(fmt::size(*size)))
                    .child(
                        div().id(SharedString::from(format!("{hid}x"))).size(px(20.0)).rounded_full().flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                            .bg(if self.hov(&hid) { t.sel } else { gpui::rgba(0) })
                            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                                if *h { m.hovered = Some(hid2.clone()) } else if m.hovered.as_deref() == Some(hid2.as_str()) { m.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| {
                                if let Some(c) = &mut m.compose {
                                    if i < c.attachments.len() {
                                        c.attachments.remove(i);
                                    }
                                    c.dirty = true;
                                }
                                cx.notify();
                            }))
                            .child(icons::icon("x", 12.0, t.ink2, t.ink2, true, false)),
                    ),
            );
        }
        let _ = window;
        let menu_el = match self.menu {
            2 => {
                let m = self.later_menu("cl_", cx, |m, at, cx| { m.menu = 0; m.send_later(at, cx); });
                Some(div().absolute().top(px(54.0)).right(px(90.0)).child(m).into_any_element())
            }
            1 => {
                let mut m = div().w(px(300.0)).max_h(px(380.0)).overflow_hidden().rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(6.0)).flex().flex_col().occlude();
                let list = self.templates.clone();
                if list.is_empty() {
                    m = m.child(div().p(px(12.0)).text_size(px(12.5)).text_color(t.ink3).child("No templates yet: make them in Settings"));
                }
                for (i, tp) in list.into_iter().enumerate() {
                    let hid: SharedString = format!("ct_{i}").into();
                    let hid2 = hid.clone();
                    let tname = tp["name"].as_str().unwrap_or("").to_string();
                    m = m.child(
                        div().id(hid.clone()).h(px(36.0)).px(px(12.0)).rounded(px(t.r_sm)).flex().items_center().text_size(px(13.0)).text_color(t.ink).cursor(CursorStyle::PointingHand)
                            .bg(if self.hov(&hid) { t.hover } else { gpui::rgba(0) })
                            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                                if *h { m.hovered = Some(hid2.to_string()) } else if m.hovered.as_deref() == Some(hid2.as_ref()) { m.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| { m.menu = 0; m.insert_template(&tp, cx); }))
                            .child(tname),
                    );
                }
                Some(div().absolute().top(px(54.0)).right(px(130.0)).child(m).into_any_element())
            }
            _ => None,
        };
        let enter = self.enter("compose");
        div().flex_1().min_w_0().h_full().flex().flex_col().relative().top(px((1.0 - enter) * 30.0)).opacity(Mail::quick(enter))
            .child(header)
            .child(fields)
            .child(div().flex_1().min_h_0().px(px(24.0)).py(px(14.0)).child(body))
            .children(any_chip.then_some(chips))
            .children(menu_el)
            .into_any_element()
    }
}

fn prefixed(p: &str, s: &str) -> String {
    let lower = s.trim_start().to_lowercase();
    if lower.starts_with(&format!("{}:", p.to_lowercase())) { s.to_string() } else { format!("{p}: {s}") }
}
