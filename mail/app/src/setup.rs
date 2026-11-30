//! Adding an account, or changing one. Google and Microsoft sign in in the
//! browser (once their client ID is set); Gmail can use an app password
//! instead; anything else is IMAP with a password, its servers looked up from
//! the address and editable.

use crate::Mail;
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, Entity, FontWeight, SharedString, Window};
use hyprshell_gpui_kit::{
    icons,
    input::{InputEvent, TextInput},
    textarea::TextArea,
};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq)]
pub enum Step {
    Pick,
    Details,
    Wait,
}

pub struct SetupState {
    pub editing: Option<Value>,
    pub step: Step,
    /// google | microsoft | other
    pub kind: &'static str,
    pub cfg: Value,
    pub pending_id: String,
    pub auth_url: String,
    pub error: String,
    pub busy: bool,
    pub show_servers: bool,
    pub app_password: bool,
    pub hosted_note: String,
    pub confirm_remove: bool,
    pub imap_sec: String,
    pub smtp_sec: String,
    pub email: Entity<TextInput>,
    pub display: Entity<TextInput>,
    pub name: Entity<TextInput>,
    pub password: Entity<TextInput>,
    pub username: Entity<TextInput>,
    pub imap_host: Entity<TextInput>,
    pub imap_port: Entity<TextInput>,
    pub smtp_host: Entity<TextInput>,
    pub smtp_port: Entity<TextInput>,
    pub client_id: Entity<TextInput>,
    pub client_secret: Entity<TextInput>,
    pub signature: Entity<TextArea>,
}

impl SetupState {
    fn use_oauth(&self) -> bool {
        (self.kind == "google" && !self.app_password) || self.kind == "microsoft"
    }
    fn provider(&self) -> &'static str {
        if self.kind == "google" { "google" } else { "microsoft" }
    }
}

impl Mail {
    pub fn open_setup(&mut self, account: Option<Value>, cx: &mut Context<Self>) {
        let t = self.theme;
        let mk = |cx: &mut Context<Self>, ph: &str| cx.new(|cx| TextInput::new(cx, ph, t.ink, t.ink3, t.accent, 13.5));
        let editing = account.clone();
        let a = account.unwrap_or(json!({}));
        let kind = match a["provider"].as_str() {
            Some("gmail") => "google",
            Some("outlook") => "microsoft",
            Some(_) => "other",
            None => "",
        };
        let st = SetupState {
            editing: editing.clone(),
            step: if editing.is_some() { Step::Details } else { Step::Pick },
            kind,
            cfg: a.clone(),
            pending_id: String::new(),
            auth_url: String::new(),
            error: String::new(),
            busy: false,
            show_servers: kind == "other",
            app_password: a["provider"] == "gmail" && a["auth"] != "oauth",
            hosted_note: String::new(),
            confirm_remove: false,
            imap_sec: a["imapSecurity"].as_str().unwrap_or("tls").to_string(),
            smtp_sec: a["smtpSecurity"].as_str().unwrap_or("starttls").to_string(),
            email: mk(cx, "you@example.com"),
            display: mk(cx, "As people see it"),
            name: mk(cx, "Personal"),
            password: cx.new(|cx| TextInput::new(cx, if editing.is_some() { "Unchanged" } else { "" }, t.ink, t.ink3, t.accent, 13.5).secret()),
            username: mk(cx, "Usually the email address"),
            imap_host: mk(cx, "imap.example.com"),
            imap_port: mk(cx, "993"),
            smtp_host: mk(cx, "smtp.example.com"),
            smtp_port: mk(cx, "587"),
            client_id: mk(cx, ""),
            client_secret: cx.new(|cx| TextInput::new(cx, "", t.ink, t.ink3, t.accent, 13.5).secret()),
            signature: cx.new(|cx| TextArea::new(cx, "", t.ink, t.ink3, t.accent, 13.5)),
        };
        let set = |cx: &mut Context<Self>, e: &Entity<TextInput>, v: &str| e.update(cx, |i, cx| i.set_text(v, cx));
        set(cx, &st.email, a["email"].as_str().unwrap_or(""));
        set(cx, &st.display, a["displayName"].as_str().unwrap_or(""));
        set(cx, &st.name, a["name"].as_str().unwrap_or(""));
        set(cx, &st.username, a["username"].as_str().unwrap_or(""));
        set(cx, &st.imap_host, a["imapHost"].as_str().unwrap_or(""));
        set(cx, &st.imap_port, &a["imapPort"].as_i64().map(|p| p.to_string()).unwrap_or_default());
        set(cx, &st.smtp_host, a["smtpHost"].as_str().unwrap_or(""));
        set(cx, &st.smtp_port, &a["smtpPort"].as_i64().map(|p| p.to_string()).unwrap_or_default());
        st.signature.update(cx, |s, cx| s.set_text(a["signature"].as_str().unwrap_or(""), None, cx));
        // The email box looks the servers up when you leave it with Enter.
        cx.subscribe(&st.email, |m: &mut Mail, _i, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                m.setup_lookup(cx);
            }
        })
        .detach();
        cx.subscribe(&st.password, |m: &mut Mail, _i, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                m.setup_connect(cx);
            }
        })
        .detach();
        self.setup = Some(st);
        self.call("oauth.clients", json!({}), cx, |m, a, cx| {
            if let Ok(v) = a {
                m.oauth_clients = v;
                cx.notify();
            }
        });
        cx.notify();
    }

    pub fn close_setup(&mut self, cx: &mut Context<Self>) {
        if self.setup.as_ref().is_some_and(|s| s.busy && s.step == Step::Wait) {
            // Waiting on the browser: going back is allowed.
        }
        self.setup = None;
        cx.notify();
    }

    fn setup_choose(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        let Some(s) = &mut self.setup else { return };
        s.kind = kind;
        s.step = Step::Details;
        s.cfg = json!({});
        let provider = match kind { "google" => "gmail", "microsoft" => "outlook", _ => "" };
        self.focus_request = Some(crate::Focus::SetupEmail);
        self.call("accounts.preset", json!({ "provider": provider }), cx, |m, a, cx| {
            if let (Ok(v), Some(s)) = (a, &mut m.setup) {
                if !v.is_null() {
                    s.cfg = v;
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn setup_lookup(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.setup else { return };
        let email = s.email.read(cx).text().trim().to_string();
        if s.kind != "other" || s.editing.is_some() || !email.contains('@') {
            return;
        }
        s.busy = true;
        self.call("accounts.autoconfig", json!({ "email": email }), cx, |m, a, cx| {
            let Some(s) = &mut m.setup else { return };
            s.busy = false;
            if let Ok(r) = a {
                // A school on Google Workspace or Microsoft 365 is either of those.
                match r["hosted"].as_str() {
                    Some("google") => {
                        s.kind = "google";
                        s.hosted_note = "This address's mail is on Google Workspace, so it signs in with Google.".into();
                    }
                    Some("microsoft") => {
                        s.kind = "microsoft";
                        let org = r["organisation"].as_str().filter(|o| !o.is_empty()).map(|o| format!("{o}'s")).unwrap_or_else(|| "This address's".into());
                        s.hosted_note = format!("{org} mail is on Microsoft 365, so it signs in with Microsoft: passwords alone aren't accepted there.");
                    }
                    _ => {
                        if r["found"] != true {
                            s.show_servers = true;
                        }
                    }
                }
                let ip = |v: &Value| v.as_i64().map(|p| p.to_string()).unwrap_or_default();
                let (ih, ipt, sh, sp) = (r["imapHost"].as_str().unwrap_or("").to_string(), ip(&r["imapPort"]), r["smtpHost"].as_str().unwrap_or("").to_string(), ip(&r["smtpPort"]));
                s.cfg = r;
                s.imap_host.update(cx, |i, cx| i.set_text(&ih, cx));
                s.imap_port.update(cx, |i, cx| i.set_text(&ipt, cx));
                s.smtp_host.update(cx, |i, cx| i.set_text(&sh, cx));
                s.smtp_port.update(cx, |i, cx| i.set_text(&sp, cx));
            }
            cx.notify();
        });
    }

    fn setup_build(&self, cx: &Context<Self>) -> Option<Value> {
        let s = self.setup.as_ref()?;
        let c = &s.cfg;
        let t = |e: &Entity<TextInput>| e.read(cx).text().trim().to_string();
        let port = |e: &Entity<TextInput>, d: i64| t(e).parse::<i64>().ok().or(c[if std::ptr::eq(e, &s.imap_port) { "imapPort" } else { "smtpPort" }].as_i64()).unwrap_or(d);
        let email = t(&s.email);
        let mut a = s.editing.clone().unwrap_or(json!({}));
        let pick = |typed: String, key: &str| if typed.is_empty() { c[key].as_str().unwrap_or("").to_string() } else { typed };
        let default_name = match s.kind { "google" => "Gmail".to_string(), "microsoft" => "Outlook".to_string(), _ => email.split('@').nth(1).unwrap_or("Mail").to_string() };
        let o = a.as_object_mut()?;
        o.insert("email".into(), json!(email));
        o.insert("name".into(), json!(if t(&s.name).is_empty() { default_name } else { t(&s.name) }));
        o.insert("displayName".into(), json!(t(&s.display)));
        o.insert("signature".into(), json!(s.signature.read(cx).text()));
        o.insert("provider".into(), json!(match s.kind { "google" => "gmail", "microsoft" => "outlook", _ => "imap" }));
        o.insert("imapHost".into(), json!(pick(t(&s.imap_host), "imapHost")));
        o.insert("imapPort".into(), json!(port(&s.imap_port, 993)));
        o.insert("imapSecurity".into(), json!(s.imap_sec));
        o.insert("smtpHost".into(), json!(pick(t(&s.smtp_host), "smtpHost")));
        o.insert("smtpPort".into(), json!(port(&s.smtp_port, 587)));
        o.insert("smtpSecurity".into(), json!(s.smtp_sec));
        o.insert("username".into(), json!(t(&s.username)));
        o.insert("auth".into(), json!(if s.use_oauth() { "oauth" } else { "password" }));
        o.insert("oauthProvider".into(), json!(if s.use_oauth() { s.provider() } else { "" }));
        o.remove("status");
        o.remove("error");
        Some(a)
    }

    fn setup_save(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.setup_build(cx) else { return };
        let Some(s) = &self.setup else { return };
        let mut args = json!({ "account": account });
        if !s.pending_id.is_empty() {
            args["pendingId"] = json!(s.pending_id);
        }
        let pw = s.password.read(cx).text();
        if !pw.is_empty() {
            args["password"] = json!(pw);
        }
        let editing = s.editing.is_some();
        self.call("accounts.save", args, cx, move |m, a, cx| {
            if let Some(s) = &mut m.setup {
                s.busy = false;
            }
            match a {
                Err(e) => {
                    if let Some(s) = &mut m.setup {
                        s.error = e;
                        s.step = Step::Details;
                    }
                }
                Ok(r) => {
                    m.setup = None;
                    m.load_meta(cx);
                    m.say(if editing { "Account updated" } else { "Added: fetching your mail" }, cx);
                    if !editing {
                        if let Some(id) = r["id"].as_str() {
                            let id = id.to_string();
                            m.go("inbox", &id, "", cx);
                        }
                    }
                }
            }
            cx.notify();
        });
    }

    /// Password accounts try both servers, then save.
    fn setup_connect(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.setup else { return };
        s.error.clear();
        let email = s.email.read(cx).text();
        if !email.contains('@') {
            s.error = "Enter the email address".into();
            cx.notify();
            return;
        }
        if s.use_oauth() {
            self.setup_sign_in(cx);
            return;
        }
        let pw = s.password.read(cx).text();
        if pw.is_empty() && s.editing.is_none() {
            s.error = "Enter the password".into();
            cx.notify();
            return;
        }
        s.busy = true;
        let Some(account) = self.setup_build(cx) else { return };
        let mut args = json!({ "account": account });
        if !pw.is_empty() {
            args["password"] = json!(pw);
        }
        self.call("accounts.test", args, cx, |m, a, cx| match a {
            Err(e) => {
                if let Some(s) = &mut m.setup {
                    s.busy = false;
                    s.error = e;
                    s.show_servers = true;
                }
                cx.notify();
            }
            Ok(_) => m.setup_save(cx),
        });
        cx.notify();
    }

    fn client_missing(&self) -> bool {
        let Some(s) = &self.setup else { return false };
        s.use_oauth() && self.oauth_clients[s.provider()]["clientId"].as_str().unwrap_or("").is_empty()
    }

    fn setup_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.client_missing() {
            if let Some(s) = &mut self.setup {
                s.error = "Add the client ID first".into();
            }
            cx.notify();
            return;
        }
        let Some(s) = &mut self.setup else { return };
        s.busy = true;
        s.step = Step::Wait;
        let args = json!({ "provider": s.provider(), "email": s.email.read(cx).text().trim(), "account": s.editing.as_ref().and_then(|a| a["id"].as_str()).unwrap_or("") });
        self.call("oauth.begin", args, cx, |m, a, cx| {
            let Some(s) = &mut m.setup else { return };
            match a {
                Err(e) => {
                    s.busy = false;
                    s.step = Step::Details;
                    s.error = e;
                }
                Ok(r) => {
                    s.pending_id = r["account"].as_str().unwrap_or("").to_string();
                    s.auth_url = r["url"].as_str().unwrap_or("").to_string();
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    /// The service says the browser sign-in finished (or failed).
    pub fn on_oauth(&mut self, ev: &Value, cx: &mut Context<Self>) {
        let Some(s) = &mut self.setup else { return };
        if ev["account"].as_str() != Some(s.pending_id.as_str()) {
            return;
        }
        if ev["ok"] != true {
            s.busy = false;
            s.step = Step::Details;
            s.error = ev["error"].as_str().unwrap_or("Signing in failed").to_string();
            cx.notify();
            return;
        }
        if let Some(e) = ev["email"].as_str() {
            if s.email.read(cx).text().is_empty() {
                s.email.update(cx, |i, cx| i.set_text(e, cx));
            }
        }
        self.setup_save(cx);
    }

    fn save_client(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.setup else { return };
        let args = json!({ "provider": s.provider(), "clientId": s.client_id.read(cx).text(), "clientSecret": s.client_secret.read(cx).text() });
        self.call("oauth.setClient", args, cx, |m, a, cx| {
            if m.fail(&a, cx) {
                return;
            }
            m.call("oauth.clients", json!({}), cx, |m, a, cx| {
                if let Ok(v) = a {
                    m.oauth_clients = v;
                    cx.notify();
                }
            });
        });
    }

    fn remove_account(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.setup.as_ref().and_then(|s| s.editing.as_ref()).and_then(|a| a["id"].as_str()).map(str::to_string) else { return };
        if !self.setup.as_ref().is_some_and(|s| s.confirm_remove) {
            if let Some(s) = &mut self.setup {
                s.confirm_remove = true;
            }
            cx.notify();
            return;
        }
        self.call("accounts.remove", json!({ "account": id }), cx, |m, a, cx| {
            if m.fail(&a, cx) {
                return;
            }
            m.setup = None;
            m.go("inbox", "", "", cx);
            m.load_meta(cx);
            m.say("Account removed", cx);
        });
    }

    // ── the sheet ────────────────────────────────────────────────────────
    pub fn setup_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(s) = &self.setup else { return div().into_any_element() };
        let (step, kind, editing, busy, error) = (s.step, s.kind, s.editing.clone(), s.busy, s.error.clone());
        let title = editing.as_ref().map(|a| a["name"].as_str().filter(|n| !n.is_empty()).or(a["email"].as_str()).unwrap_or("Account").to_string()).unwrap_or_else(|| "Add an account".into());
        let mut col = div().flex().flex_col().gap(px(12.0)).child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(title));

        match step {
            Step::Pick => {
                for (k, n, sub, glyph) in [
                    ("google", "Google", "Gmail, or a school or work Google account", "mail"),
                    ("microsoft", "Microsoft", "Outlook, Hotmail, Live, or Microsoft 365 for school or work", "mail"),
                    ("other", "Other", "Any IMAP account: school, work, iCloud, Fastmail, your own server", "globe"),
                ] {
                    let id = format!("su_kind_{k}");
                    let over = self.hov(&id);
                    let id2 = id.clone();
                    col = col.child(
                        div().id(SharedString::from(id)).h(px(60.0)).px(px(16.0)).rounded(px(t.r_sm)).bg(if over { t.sel } else { t.hover }).border_1().border_color(t.rule).flex().items_center().gap(px(14.0)).cursor(CursorStyle::PointingHand)
                            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                                if *h { m.hovered = Some(id2.clone()) } else if m.hovered.as_deref() == Some(id2.as_str()) { m.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| m.setup_choose(k, cx)))
                            .child(icons::icon(glyph, 24.0, t.ink2, t.accent, false, false))
                            .child(div().flex().flex_col().child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(n)).child(div().text_size(px(11.5)).text_color(t.ink3).child(sub))),
                    );
                }
            }
            Step::Wait => {
                col = col.child(div().text_size(px(13.0)).text_color(t.ink).child("Finish signing in in your browser. This window carries on by itself when you have."));
                let url = self.setup.as_ref().map(|s| s.auth_url.clone()).unwrap_or_default();
                if !url.is_empty() {
                    let u = url.clone();
                    col = col.child(
                        div().id("su_open").text_size(px(12.0)).text_color(if self.hov("su_open") { t.accent } else { t.ink3 }).cursor(CursorStyle::PointingHand)
                            .on_hover(cx.listener(|m, h: &bool, _w, cx| {
                                if *h { m.hovered = Some("su_open".into()) } else if m.hov("su_open") { m.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |_m, _e: &ClickEvent, _w, _cx| {
                                let _ = std::process::Command::new("xdg-open").arg(&u).spawn();
                            }))
                            .child("Browser didn't open? Open the sign-in page."),
                    );
                }
            }
            Step::Details => {
                let s = self.setup.as_ref().unwrap();
                let (email, display, name, password) = (s.email.clone(), s.display.clone(), s.name.clone(), s.password.clone());
                let (username, ih, ip, sh, sp) = (s.username.clone(), s.imap_host.clone(), s.imap_port.clone(), s.smtp_host.clone(), s.smtp_port.clone());
                let (cid, csec, sig) = (s.client_id.clone(), s.client_secret.clone(), s.signature.clone());
                let (app_pw, show_servers, hosted, imap_sec, smtp_sec) = (s.app_password, s.show_servers, s.hosted_note.clone(), s.imap_sec.clone(), s.smtp_sec.clone());
                let oauth = s.use_oauth();
                let provider = s.provider();
                col = col.child(self.labelled("Email", &email, window, cx)).child(self.labelled("Your name", &display, window, cx)).child(self.labelled("Call it", &name, window, cx));
                if !hosted.is_empty() {
                    col = col.child(div().text_size(px(12.0)).text_color(t.accent).child(hosted));
                }
                if kind == "google" {
                    col = col.child(self.segmented("su_gmode", &[("Sign in with Google", !app_pw), ("App password", app_pw)], cx, |m, i, cx| {
                        if let Some(s) = &mut m.setup {
                            s.app_password = i == 1;
                        }
                        cx.notify();
                    }));
                    if app_pw {
                        col = col.child(div().text_size(px(11.5)).text_color(t.ink3).child("Make one at myaccount.google.com → Security → 2-Step Verification → App passwords, and paste it below."));
                    }
                }
                if oauth && self.client_missing() {
                    let how = if provider == "google" {
                        "Signing in with Google needs a client ID of your own, free and made once: console.cloud.google.com → APIs & Services → Credentials → Create credentials → OAuth client ID → Desktop app. Enable the Gmail API and add yourself as a test user."
                    } else {
                        "Signing in with Microsoft needs a client ID of your own, free and made once: entra.microsoft.com → App registrations → New registration, with \"Personal Microsoft accounts and any organisation\" and the redirect \"Mobile and desktop\" http://localhost. Add the IMAP.AccessAsUser.All and SMTP.Send permissions."
                    };
                    let mut box_ = div().p(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).flex().flex_col().gap(px(8.0)).child(div().text_size(px(11.5)).text_color(t.ink2).child(how)).child(self.labelled("Client ID", &cid, window, cx));
                    if provider == "google" {
                        box_ = box_.child(self.labelled("Secret", &csec, window, cx));
                    }
                    box_ = box_.child(div().flex().child(self.dbtn("su_savecid", "Save client ID", false, cx, |m, cx| m.save_client(cx))));
                    col = col.child(box_);
                }
                if !oauth {
                    col = col.child(self.labelled(if kind == "google" { "App password" } else { "Password" }, &password, window, cx));
                    col = col.child(
                        div().id("su_servers").text_size(px(12.0)).text_color(t.accent).cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|m, _e: &ClickEvent, _w, cx| {
                                if let Some(s) = &mut m.setup {
                                    s.show_servers = !s.show_servers;
                                }
                                cx.notify();
                            }))
                            .child(if show_servers { "Hide server settings" } else { "Server settings" }),
                    );
                    if show_servers {
                        let sec = |this: &mut Mail, id: &str, cur: &str, imap: bool, cx: &mut Context<Mail>| {
                            let opts = [("SSL/TLS", cur == "tls"), ("STARTTLS", cur == "starttls"), ("None (this computer)", cur == "none")];
                            this.segmented(id, &opts, cx, move |m, i, cx| {
                                let v = ["tls", "starttls", "none"][i].to_string();
                                if let Some(s) = &mut m.setup {
                                    if imap { s.imap_sec = v } else { s.smtp_sec = v }
                                }
                                cx.notify();
                            })
                        };
                        let imap_seg = sec(self, "su_isec", &imap_sec, true, cx);
                        let smtp_seg = sec(self, "su_ssec", &smtp_sec, false, cx);
                        col = col
                            .child(self.labelled("Username", &username, window, cx))
                            .child(div().flex().gap(px(8.0)).child(div().flex_1().child(self.labelled("Incoming", &ih, window, cx))).child(div().w(px(90.0)).child(self.labelled("Port", &ip, window, cx))))
                            .child(imap_seg)
                            .child(div().flex().gap(px(8.0)).child(div().flex_1().child(self.labelled("Outgoing", &sh, window, cx))).child(div().w(px(90.0)).child(self.labelled("Port", &sp, window, cx))))
                            .child(smtp_seg);
                    }
                }
                if editing.is_some() {
                    col = col.child(self.area_box("Signature", &sig, 90.0, window, cx));
                }
            }
        }
        if !error.is_empty() {
            col = col.child(div().text_size(px(12.0)).text_color(t.accent).child(error));
        }
        // The buttons.
        let mut row = div().flex().items_center().gap(px(10.0)).pt(px(4.0));
        if editing.is_some() && step == Step::Details {
            let confirm = self.setup.as_ref().is_some_and(|s| s.confirm_remove);
            row = row.child(self.dbtn("su_remove", if confirm { "Really remove it?" } else { "Remove account" }, false, cx, |m, cx| m.remove_account(cx)));
        }
        row = row.child(div().flex_1()).child(self.dbtn("su_cancel", "Cancel", false, cx, |m, cx| m.close_setup(cx)));
        if step == Step::Details {
            let label = if busy { "Connecting…" } else if self.setup.as_ref().is_some_and(|s| s.use_oauth()) { if editing.is_some() { "Sign in again" } else { "Sign in" } } else if editing.is_some() { "Save" } else { "Connect" };
            row = row.child(self.dbtn("su_go", label, true, cx, |m, cx| m.setup_connect(cx)));
            if editing.is_some() && self.setup.as_ref().is_some_and(|s| s.use_oauth()) {
                row = row.child(self.dbtn("su_savechg", "Save changes", false, cx, |m, cx| m.setup_save(cx)));
            }
        }
        col = col.child(row);
        self.sheet(560.0, col.into_any_element(), |m, cx| m.close_setup(cx), cx)
    }
}
