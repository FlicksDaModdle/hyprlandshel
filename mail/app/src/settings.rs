//! Settings: the accounts, reading and writing, templates, the address book,
//! notifications, and the sign-in apps' client IDs.

use crate::Mail;
use gpui::{div, prelude::*, px, ClickEvent, Context, Entity, FontWeight, Window};
use hyprshell_gpui_kit::{input::TextInput, textarea::TextArea};
use serde_json::{json, Value};

pub struct TplState {
    pub id: i64,
    pub name: Entity<TextInput>,
    pub subject: Entity<TextInput>,
    pub body: Entity<TextArea>,
}

pub struct PersonState {
    pub editing: bool,
    pub name: Entity<TextInput>,
    pub email: Entity<TextInput>,
}

pub struct ClientState {
    pub provider: &'static str,
    pub id: Entity<TextInput>,
    pub secret: Entity<TextInput>,
}

impl Mail {
    fn setting_bool(&self, k: &str, d: bool) -> bool {
        self.settings.get(k).and_then(|v| v.as_bool()).unwrap_or(d)
    }

    pub fn set_setting(&mut self, k: &str, v: Value, cx: &mut Context<Self>) {
        if let Some(o) = self.settings.as_object_mut() {
            o.insert(k.to_string(), v.clone());
        }
        self.call("settings.set", json!({ "key": k, "value": v }), cx, |_, _, _| {});
        cx.notify();
    }

    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.place = crate::Place { view: "settings".into(), account: String::new(), folder: String::new() };
        self.open = None;
        self.thread.clear();
        self.compose = None;
        self.load_side(cx);
        self.call("contacts.list", json!({}), cx, |m, a, cx| {
            if let Ok(Value::Array(v)) = a {
                m.contacts = v;
                cx.notify();
            }
        });
        self.call("oauth.clients", json!({}), cx, |m, a, cx| {
            if let Ok(v) = a {
                m.oauth_clients = v;
                cx.notify();
            }
        });
        cx.notify();
    }

    fn open_template(&mut self, t: Option<Value>, cx: &mut Context<Self>) {
        let th = self.theme;
        let t = t.unwrap_or(json!({ "id": 0, "name": "", "subject": "", "body": "" }));
        let name = cx.new(|cx| TextInput::new(cx, "Name", th.ink, th.ink3, th.accent, 13.5));
        let subject = cx.new(|cx| TextInput::new(cx, "Subject (optional)", th.ink, th.ink3, th.accent, 13.5));
        let body = cx.new(|cx| TextArea::new(cx, "The message", th.ink, th.ink3, th.accent, 13.5));
        name.update(cx, |i, cx| i.set_text(t["name"].as_str().unwrap_or(""), cx));
        subject.update(cx, |i, cx| i.set_text(t["subject"].as_str().unwrap_or(""), cx));
        body.update(cx, |b, cx| b.set_text(t["body"].as_str().unwrap_or(""), None, cx));
        self.tpl = Some(TplState { id: t["id"].as_i64().unwrap_or(0), name, subject, body });
        cx.notify();
    }

    fn save_template(&mut self, cx: &mut Context<Self>) {
        let Some(t) = &self.tpl else { return };
        let (name, subject, body) = (t.name.read(cx).text().trim().to_string(), t.subject.read(cx).text(), t.body.read(cx).text());
        if name.is_empty() {
            self.say("Give it a name", cx);
            return;
        }
        self.call("templates.save", json!({ "id": t.id, "name": name, "subject": subject, "body": body }), cx, |m, a, cx| {
            if m.fail(&a, cx) {
                return;
            }
            m.tpl = None;
            m.load_side(cx);
            cx.notify();
        });
    }

    fn open_person(&mut self, p: Option<Value>, cx: &mut Context<Self>) {
        let th = self.theme;
        let editing = p.is_some();
        let p = p.unwrap_or(json!({}));
        let name = cx.new(|cx| TextInput::new(cx, "Name", th.ink, th.ink3, th.accent, 13.5));
        let email = cx.new(|cx| TextInput::new(cx, "name@example.com", th.ink, th.ink3, th.accent, 13.5));
        name.update(cx, |i, cx| i.set_text(p["name"].as_str().unwrap_or(""), cx));
        email.update(cx, |i, cx| i.set_text(p["email"].as_str().unwrap_or(""), cx));
        self.person = Some(PersonState { editing, name, email });
        cx.notify();
    }

    fn reload_contacts(&mut self, cx: &mut Context<Self>) {
        self.call("contacts.list", json!({}), cx, |m, a, cx| {
            if let Ok(Value::Array(v)) = a {
                m.contacts = v;
                cx.notify();
            }
        });
    }

    fn open_client(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        let th = self.theme;
        let id = cx.new(|cx| TextInput::new(cx, "", th.ink, th.ink3, th.accent, 13.5));
        let secret = cx.new(|cx| TextInput::new(cx, "Unchanged", th.ink, th.ink3, th.accent, 13.5).secret());
        id.update(cx, |i, cx| i.set_text(self.oauth_clients[provider]["clientId"].as_str().unwrap_or(""), cx));
        self.oauth_app = Some(ClientState { provider, id, secret });
        cx.notify();
    }

    fn section(&self, title: &str, rows: Vec<gpui::AnyElement>) -> gpui::AnyElement {
        let t = self.theme;
        let mut body = div().rounded(px(t.r_sm + 2.0)).bg(t.hover).flex().flex_col().overflow_hidden();
        for r in rows {
            body = body.child(r);
        }
        div().flex().flex_col().gap(px(8.0))
            .child(div().px(px(6.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(title.to_uppercase()))
            .child(body)
            .into_any_element()
    }

    pub fn settings_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let mut page = div().w_full().max_w(px(760.0)).flex().flex_col().gap(px(22.0)).px(px(28.0)).py(px(24.0))
            .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Settings"));

        // Accounts.
        let mut rows: Vec<gpui::AnyElement> = vec![];
        for (i, a) in self.accounts.clone().into_iter().enumerate() {
            let name = a["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Account").to_string();
            let email = a["email"].as_str().unwrap_or("").to_string();
            let status = if a["error"].as_str().is_some_and(|e| !e.is_empty()) { a["error"].as_str().unwrap_or("").to_string() } else { a["status"].as_str().unwrap_or("").to_string() };
            let (id, acc) = (a["id"].as_str().unwrap_or("").to_string(), a.clone());
            let check = self.dbtn(&format!("st_chk{i}"), "Check now", false, cx, { let id = id.clone(); move |m, cx| m.call("sync", json!({ "account": id }), cx, |m, a, cx| { if !m.fail(&a, cx) { m.say("Checking for mail", cx); } }) });
            let edit = self.dbtn(&format!("st_edit{i}"), "Edit", false, cx, move |m, cx| m.open_setup(Some(acc.clone()), cx));
            rows.push(self.setting_row(&format!("{name}  ·  {email}"), &status, div().flex().gap(px(8.0)).child(check).child(edit).into_any_element()));
        }
        let add = self.dbtn("st_add", "Add…", true, cx, |m, cx| m.open_setup(None, cx));
        rows.push(self.setting_row("Add an account", "Gmail, Outlook, or any IMAP account", add));
        page = page.child(self.section("Accounts", rows));

        // Reading.
        let threads = self.setting_bool("threads", true);
        let mark = self.setting_bool("markReadOnOpen", true);
        let sw1 = self.switch("st_threads", threads, cx, |m, on, cx| { m.set_setting("threads", json!(on), cx); m.load_list(cx); });
        let sw2 = self.switch("st_mark", mark, cx, |m, on, cx| m.set_setting("markReadOnOpen", json!(on), cx));
        page = page.child(self.section("Reading", vec![
            self.setting_row("Conversations", "Group replies with what they answer", sw1),
            self.setting_row("Mark as read when opened", "", sw2),
        ]));

        // Writing.
        let undo = self.settings["undoSend"].as_i64().unwrap_or(5);
        let opts = [("Off", undo == 0), ("5 s", undo == 5), ("10 s", undo == 10), ("30 s", undo == 30)];
        let seg = self.segmented("st_undo", &opts, cx, |m, i, cx| m.set_setting("undoSend", json!([0, 5, 10, 30][i]), cx));
        page = page.child(self.section("Writing", vec![
            self.setting_row("Undo send", "How long a sent message waits, so you can take it back", seg),
            self.setting_row("Signatures", "Set one for each account under its Edit", div().into_any_element()),
        ]));

        // Templates.
        let mut rows: Vec<gpui::AnyElement> = vec![];
        for (i, tp) in self.templates.clone().into_iter().enumerate() {
            let (id, t2) = (tp["id"].as_i64().unwrap_or(0), tp.clone());
            let edit = self.dbtn(&format!("st_te{i}"), "Edit", false, cx, move |m, cx| m.open_template(Some(t2.clone()), cx));
            let del = self.dbtn(&format!("st_td{i}"), "Delete", false, cx, move |m, cx| m.call("templates.delete", json!({ "id": id }), cx, |m, _a, cx| m.load_side(cx)));
            rows.push(self.setting_row(tp["name"].as_str().unwrap_or(""), tp["subject"].as_str().unwrap_or(""), div().flex().gap(px(8.0)).child(edit).child(del).into_any_element()));
        }
        let new = self.dbtn("st_tnew", "New…", false, cx, |m, cx| m.open_template(None, cx));
        rows.push(self.setting_row(if self.templates.is_empty() { "No templates yet" } else { "New template" }, "Text you write often, inserted from the Templates button when writing", new));
        page = page.child(self.section("Templates", rows));

        // Notifications.
        let notify = self.setting_bool("notify", true);
        let swn = self.switch("st_notify", notify, cx, |m, on, cx| m.set_setting("notify", json!(on), cx));
        page = page.child(self.section("Notifications", vec![self.setting_row("New mail", "A notification when something arrives", swn)]));

        // The address book.
        let mut rows: Vec<gpui::AnyElement> = vec![];
        let addp = self.dbtn("st_padd", "Add person…", false, cx, |m, cx| m.open_person(None, cx));
        rows.push(self.setting_row("People", "Learnt from the mail you write and receive; the people you write to most come first when you type an address", addp));
        for (i, c) in self.contacts.clone().into_iter().take(40).enumerate() {
            let (e, n) = (c["email"].as_str().unwrap_or("").to_string(), c["name"].as_str().unwrap_or("").to_string());
            let (c2, e2) = (c.clone(), e.clone());
            let edit = self.dbtn(&format!("st_pe{i}"), "Edit", false, cx, move |m, cx| m.open_person(Some(c2.clone()), cx));
            let forget = self.dbtn(&format!("st_pf{i}"), "Forget", false, cx, move |m, cx| m.call("contacts.delete", json!({ "email": e2 }), cx, |m, _a, cx| m.reload_contacts(cx)));
            rows.push(self.setting_row(if n.is_empty() { &e } else { &n }, if n.is_empty() { "" } else { &e }, div().flex().gap(px(8.0)).child(edit).child(forget).into_any_element()));
        }
        page = page.child(self.section("Address book", rows));

        // Sign-in apps.
        let g = self.oauth_clients["google"]["clientId"].as_str().filter(|s| !s.is_empty()).is_some();
        let ms = self.oauth_clients["microsoft"]["clientId"].as_str().filter(|s| !s.is_empty()).is_some();
        let gb = self.dbtn("st_cg", "Set…", false, cx, |m, cx| m.open_client("google", cx));
        let mb = self.dbtn("st_cm", "Set…", false, cx, |m, cx| m.open_client("microsoft", cx));
        page = page.child(self.section("Sign-in apps", vec![
            self.setting_row("Google client ID", if g { "Set" } else { "Not set: needed to sign in with Google" }, gb),
            self.setting_row("Microsoft client ID", if ms { "Set" } else { "Not set: needed to sign in with Microsoft" }, mb),
        ]));

        let enter = self.enter("settings");
        div().id("settings_pane").flex_1().min_w_0().h_full().overflow_y_scroll().flex().justify_center().relative().top(px((1.0 - enter) * 12.0)).opacity(enter.clamp(0.0, 1.0)).child(page).into_any_element()
    }

    // ── the little sheets ────────────────────────────────────────────────
    pub fn tpl_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(s) = &self.tpl else { return div().into_any_element() };
        let (name, subject, body, id) = (s.name.clone(), s.subject.clone(), s.body.clone(), s.id);
        let col = div().flex().flex_col().gap(px(12.0))
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(if id > 0 { "Edit template" } else { "New template" }))
            .child(self.labelled("Name", &name, window, cx))
            .child(self.labelled("Subject", &subject, window, cx))
            .child(self.area_box("Message", &body, 200.0, window, cx))
            .child(div().flex().gap(px(10.0)).child(div().flex_1()).child(self.dbtn("tp_cancel", "Cancel", false, cx, |m, cx| { m.tpl = None; cx.notify(); })).child(self.dbtn("tp_save", "Save", true, cx, |m, cx| m.save_template(cx))));
        self.sheet(560.0, col.into_any_element(), |m, cx| { m.tpl = None; cx.notify(); }, cx)
    }

    pub fn person_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(s) = &self.person else { return div().into_any_element() };
        let (name, email, editing) = (s.name.clone(), s.email.clone(), s.editing);
        let col = div().flex().flex_col().gap(px(12.0))
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(if editing { "Edit person" } else { "Add a person" }))
            .child(self.labelled("Name", &name, window, cx))
            .child(self.labelled("Email", &email, window, cx))
            .child(div().flex().gap(px(10.0)).child(div().flex_1()).child(self.dbtn("pp_cancel", "Cancel", false, cx, |m, cx| { m.person = None; cx.notify(); })).child(self.dbtn("pp_save", "Save", true, cx, |m, cx| {
                let Some(p) = &m.person else { return };
                let (n, e) = (p.name.read(cx).text(), p.email.read(cx).text());
                if !e.contains('@') {
                    m.say("Enter an email address", cx);
                    return;
                }
                m.call("contacts.save", json!({ "email": e, "name": n }), cx, |m, a, cx| {
                    if m.fail(&a, cx) {
                        return;
                    }
                    m.person = None;
                    m.reload_contacts(cx);
                });
            })));
        self.sheet(440.0, col.into_any_element(), |m, cx| { m.person = None; cx.notify(); }, cx)
    }

    pub fn client_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(s) = &self.oauth_app else { return div().into_any_element() };
        let (id, secret, provider) = (s.id.clone(), s.secret.clone(), s.provider);
        let mut col = div().flex().flex_col().gap(px(12.0))
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(if provider == "google" { "Google client ID" } else { "Microsoft client ID" }))
            .child(div().text_size(px(12.0)).text_color(t.ink3).child("Google and Microsoft only let apps sign in with a client ID registered with them. Make your own once; it is free."))
            .child(self.labelled("Client ID", &id, window, cx));
        if provider == "google" {
            col = col.child(self.labelled("Secret", &secret, window, cx));
        }
        let col = col.child(div().flex().gap(px(10.0)).child(div().flex_1()).child(self.dbtn("cl_cancel", "Cancel", false, cx, |m, cx| { m.oauth_app = None; cx.notify(); })).child(self.dbtn("cl_save", "Save", true, cx, |m, cx| {
            let Some(c) = &m.oauth_app else { return };
            let args = json!({ "provider": c.provider, "clientId": c.id.read(cx).text(), "clientSecret": c.secret.read(cx).text() });
            m.call("oauth.setClient", args, cx, |m, a, cx| {
                if m.fail(&a, cx) {
                    return;
                }
                m.oauth_app = None;
                m.call("oauth.clients", json!({}), cx, |m, a, cx| {
                    if let Ok(v) = a {
                        m.oauth_clients = v;
                        cx.notify();
                    }
                });
            });
        })));
        self.sheet(480.0, col.into_any_element(), |m, cx| { m.oauth_app = None; cx.notify(); }, cx)
    }
}
