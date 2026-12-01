//! Small pieces the sheets and Settings share: dialog buttons, labelled boxes,
//! switches, segmented choices and the scrim a sheet sits on.

use crate::Mail;
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, CursorStyle, Entity, FontWeight, MouseButton, MouseDownEvent, SharedString, Window};
use hyprshell_gpui_kit::{input::TextInput, textarea::TextArea};

impl Mail {
    pub fn dbtn(&mut self, id: &str, label: &str, primary: bool, cx: &mut Context<Self>, act: impl Fn(&mut Mail, &mut Context<Mail>) + 'static) -> AnyElement {
        let t = self.theme;
        let id: SharedString = id.to_string().into();
        let over = self.hov(&id);
        let id2 = id.clone();
        let tint = self.springs.get(&format!("db_{id}"), if over { 1.0 } else { 0.0 }, 130.0, 0.0) as f32;
        let (base, hot) = if primary { (t.accent, crate::theme_mix(t.accent)) } else { (t.hover, t.sel) };
        div().id(id).h(px(34.0)).px(px(18.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
            .bg(crate::theme_mix_between(base, hot, tint))
            .text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(if primary { t.on_accent } else { t.ink })
            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                if *h { m.hovered = Some(id2.to_string()) } else if m.hovered.as_deref() == Some(id2.as_ref()) { m.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| act(m, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    /// A label over a one-line box.
    pub fn labelled(&self, label: &str, input: &Entity<TextInput>, window: &Window, cx: &gpui::App) -> AnyElement {
        let t = self.theme;
        let focused = input.read(cx).focus_handle.is_focused(window);
        div().flex().flex_col().gap(px(5.0)).w_full()
            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink2).child(label.to_string()))
            .child(
                div().h(px(36.0)).px(px(11.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(if focused { t.accent } else { t.rule }).flex().items_center()
                    .child(div().flex_1().min_w_0().child(input.clone())),
            )
            .into_any_element()
    }

    pub fn area_box(&self, label: &str, area: &Entity<TextArea>, height: f32, window: &Window, cx: &gpui::App) -> AnyElement {
        let t = self.theme;
        let focused = area.read(cx).focus_handle.is_focused(window);
        div().flex().flex_col().gap(px(5.0)).w_full()
            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink2).child(label.to_string()))
            .child(div().h(px(height)).px(px(8.0)).py(px(6.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(if focused { t.accent } else { t.rule }).child(area.clone()))
            .into_any_element()
    }

    /// One of several choices, as joined buttons.
    pub fn segmented(&mut self, id: &str, options: &[(&str, bool)], cx: &mut Context<Self>, pick: impl Fn(&mut Mail, usize, &mut Context<Mail>) + 'static + Clone) -> AnyElement {
        let t = self.theme;
        let mut row = div().flex().p(px(3.0)).rounded_full().bg(t.hover).gap(px(2.0));
        for (i, (label, on)) in options.iter().enumerate() {
            let hid: SharedString = format!("{id}{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let pick = pick.clone();
            row = row.child(
                div().id(hid).h(px(28.0)).px(px(14.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                    .bg(if *on { t.accent } else if over { t.sel } else { gpui::rgba(0) })
                    .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if *on { t.on_accent } else { t.ink })
                    .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                        if *h { m.hovered = Some(hid2.to_string()) } else if m.hovered.as_deref() == Some(hid2.as_ref()) { m.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| pick(m, i, cx)))
                    .child(label.to_string()),
            );
        }
        row.into_any_element()
    }

    pub fn switch(&mut self, id: &str, on: bool, cx: &mut Context<Self>, toggle: impl Fn(&mut Mail, bool, &mut Context<Mail>) + 'static) -> AnyElement {
        let t = self.theme;
        let id: SharedString = id.to_string().into();
        let kx = self.springs.get(&format!("sw_{id}"), if on { 1.0 } else { 0.0 }, 240.0, 0.6) as f32;
        div().id(id).w(px(42.0)).h(px(24.0)).rounded_full().flex_none().relative().cursor(CursorStyle::PointingHand)
            .bg(crate::theme_mix_between(t.sel, t.accent, kx))
            .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| toggle(m, !on, cx)))
            .child(div().absolute().top(px(3.0)).left(px(3.0 + 18.0 * kx)).size(px(18.0)).rounded_full().bg(if on { t.on_accent } else { t.ink2 }))
            .into_any_element()
    }

    /// A row of Settings: a title and what it does, with the control at the right.
    pub fn setting_row(&self, title: &str, note: &str, control: AnyElement) -> AnyElement {
        let t = self.theme;
        div().min_h(px(54.0)).px(px(16.0)).py(px(10.0)).flex().flex_wrap().items_center().gap(px(10.0)).border_b_1().border_color(t.rule)
            .child(
                div().flex_1().min_w(px(150.0)).flex().flex_col().gap(px(2.0))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(title.to_string()))
                    .children((!note.is_empty()).then(|| div().text_size(px(12.0)).text_color(t.ink3).child(note.to_string()))),
            )
            .child(control)
            .into_any_element()
    }

    /// A sheet over the whole window: a dimmed backdrop, the box in the middle.
    pub fn sheet(&mut self, width: f32, content: AnyElement, close: impl Fn(&mut Mail, &mut Context<Mail>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let v = self.enter(&format!("sheet_{width}"));
        div().absolute().size_full().flex().items_center().justify_center().bg(gpui::rgba((0x66 as f32 * Self::quick(v)) as u32)).occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(move |m, _e: &MouseDownEvent, _w, cx| close(m, cx)))
            .child(
                div().w(px(width.min((self.win_w - 24.0).max(260.0)))).relative().top(px((1.0 - v) * 36.0)).opacity(Self::quick(v)).max_h(px(760.0)).rounded(px(t.r_sm + 8.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(22.0)).flex().flex_col().gap(px(14.0)).overflow_hidden()
                    .on_mouse_down(MouseButton::Left, cx.listener(|_m, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .child(content),
            )
            .into_any_element()
    }

    /// The times to offer for snoozing or sending later, and a box for any other.
    pub fn later_menu(&mut self, prefix: &str, cx: &mut Context<Self>, pick: impl Fn(&mut Mail, i64, &mut Context<Mail>) + Clone + 'static) -> AnyElement {
        let t = self.theme;
        let v = self.enter(&format!("later_{prefix}"));
        let mut menu = div().w(px(272.0)).relative().top(px((1.0 - v) * 16.0)).opacity(Self::quick(v)).rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(6.0)).flex().flex_col().occlude();
        for (i, (label, at)) in crate::fmt::later_choices(crate::now(), self.tz).into_iter().enumerate() {
            let hid: SharedString = format!("{prefix}{i}").into();
            let hid2 = hid.clone();
            let pick = pick.clone();
            let (sd, ck) = (crate::fmt::short_date(at, self.tz), crate::fmt::clock(at, self.tz));
            let when = if sd == ck { ck } else { format!("{sd}, {ck}") };
            menu = menu.child(
                div().id(hid.clone()).h(px(36.0)).px(px(12.0)).rounded(px(t.r_sm)).flex().items_center().justify_between().cursor(CursorStyle::PointingHand)
                    .bg(if self.hov(&hid) { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                        if *h { m.hovered = Some(hid2.to_string()) } else if m.hovered.as_deref() == Some(hid2.as_ref()) { m.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| pick(m, at, cx)))
                    .child(div().text_size(px(13.0)).text_color(t.ink).child(label))
                    .child(div().text_size(px(11.5)).text_color(t.ink3).child(when)),
            );
        }
        let input = self.later_input.clone();
        let pick2 = pick.clone();
        let set = self.dbtn(&format!("{prefix}set"), "Set", true, cx, move |m, cx| {
            let text = m.later_input.read(cx).text();
            match crate::fmt::parse_when(&text, m.tz) {
                Some(at) if at > crate::now() => pick2(m, at, cx),
                Some(_) => m.say("That time has already passed", cx),
                None => m.say("Write a time like 2026-12-24 09:00", cx),
            }
        });
        menu = menu.child(
            div().mt(px(4.0)).pt(px(8.0)).px(px(6.0)).pb(px(4.0)).border_t_1().border_color(t.rule).flex().flex_col().gap(px(6.0))
                .child(div().text_size(px(11.5)).text_color(t.ink3).child("Another time, as 2026-12-24 09:00"))
                .child(div().flex().gap(px(8.0)).items_center()
                    .child(div().flex_1().h(px(32.0)).px(px(10.0)).rounded(px(t.r_sm)).bg(t.hover).flex().items_center().child(div().flex_1().min_w_0().child(input)))
                    .child(set)),
        );
        menu.into_any_element()
    }

    /// A small menu of actions.
    pub fn popup(&mut self, prefix: &str, rows: Vec<(String, std::rc::Rc<dyn Fn(&mut Mail, &mut Context<Mail>)>)>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let v = self.enter(&format!("pop_{prefix}"));
        let mut menu = div().w(px(230.0)).relative().top(px((1.0 - v) * 16.0)).opacity(Self::quick(v)).max_h(px(420.0)).overflow_hidden().rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(6.0)).flex().flex_col().occlude();
        for (i, (label, run)) in rows.into_iter().enumerate() {
            let hid: SharedString = format!("{prefix}{i}").into();
            let hid2 = hid.clone();
            menu = menu.child(
                div().id(hid.clone()).h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).flex().items_center().text_size(px(13.0)).text_color(t.ink).cursor(CursorStyle::PointingHand)
                    .bg(if self.hov(&hid) { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                        if *h { m.hovered = Some(hid2.to_string()) } else if m.hovered.as_deref() == Some(hid2.as_ref()) { m.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| run(m, cx)))
                    .child(label),
            );
        }
        menu.into_any_element()
    }

    /// 0 to 1 when something first appears (a menu, a sheet, a message being opened).
    pub fn enter(&mut self, key: &str) -> f32 {
        self.springs.enter(&format!("e:{key}"), 190.0, 0.7) as f32
    }

    /// Opacity that is done early: motion carries the entrance, not the fade.
    pub fn quick(v: f32) -> f32 {
        (v * 3.5).clamp(0.0, 1.0)
    }
}
