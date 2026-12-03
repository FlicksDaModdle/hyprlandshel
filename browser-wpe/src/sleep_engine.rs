//! The engine's half of sleeping tabs: asking the page whether it can be let go, keeping what
//! WebKit knows of the tab (its Back and Forward history, where each page was scrolled to), and
//! giving it back to the new view when the tab wakes.

use super::*;

pub(super) struct Asleep {
    state: Option<glib::Bytes>,
    zoom: f64,
    muted: bool,
}

/// Whether the page holds something a reload would lose, or is doing something: '' when not.
const BUSY: &str = r#"(() => {
  for (const f of document.querySelectorAll('textarea,input')) {
    if (['hidden','submit','button','reset','image','search','file','range','color'].includes(f.type)) continue;
    if (f.type === 'checkbox' || f.type === 'radio') { if (f.checked !== f.defaultChecked) return 'form'; }
    else if (f.value && f.value !== f.defaultValue) return 'form';
  }
  for (const e of document.querySelectorAll('[contenteditable=""],[contenteditable="true"]'))
    if (e.dataset.hsTyped) return 'form';
  for (const m of document.querySelectorAll('video,audio'))
    if (!m.paused && !m.ended && !m.muted && m.volume > 0) return 'media';
  if (document.fullscreenElement || document.pictureInPictureElement) return 'media';
  return '';
})()"#;

/// Marks the boxes typed into that keep no default to compare with (a rich text editor).
pub(super) const TYPED: &str = "addEventListener('input', e => { const t = e.target; if (t && t.isContentEditable) { const h = t.closest('[contenteditable]'); if (h) h.dataset.hsTyped = '1'; } }, true);";

/// Puts the tab to sleep, unless it is busy (`force`: the person asked, only a call stops it).
pub(super) fn sleep(host: &Rc<Host>, id: u64, force: bool) {
    let Some(view) = host.tabs.borrow().get(&id).map(|t| t.view.clone()) else {
        let _ = host.ev.unbounded_send(Ev::Slept { id, title: String::new(), uri: String::new() });
        return;
    };
    let h = host.clone();
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let calling = view.camera_capture_state() != wk::MediaCaptureState::None || view.microphone_capture_state() != wk::MediaCaptureState::None || view.display_capture_state() != wk::MediaCaptureState::None;
        let busy = if calling {
            true
        } else if force {
            false
        } else if view.is_playing_audio() {
            true
        } else {
            // A page too stuck to answer is let go after a moment.
            let ask = view.evaluate_javascript_future(BUSY, Some("hs-sleep"), None);
            match futures::future::select(ask, glib::timeout_future(std::time::Duration::from_secs(3))).await {
                futures::future::Either::Left((Ok(v), _)) => !v.to_str().is_empty(),
                _ => false,
            }
        };
        // (It may have been closed while the page was asked.)
        if !h.tabs.borrow().get(&id).is_some_and(|t| t.view == view) {
            return;
        }
        if busy {
            let _ = h.ev.unbounded_send(Ev::Stayed { id, asked: force });
            return;
        }
        let kept = Asleep { state: view.session_state().and_then(|s| s.serialize()), zoom: view.zoom_level(), muted: view.is_muted() };
        h.asleep.borrow_mut().insert(id, kept);
        // (Ending the process blanks the view's title and address on the way out: what they were
        // goes with the news.)
        let title = view.title().map(|s| s.to_string()).unwrap_or_default();
        let uri = view.uri().map(|s| s.to_string()).unwrap_or_default();
        end_process(&h, id);
        h.insp_ucms.borrow_mut().remove(&id);
        h.tabs.borrow_mut().remove(&id);
        h.slots.lock().unwrap().remove(&id);
        let _ = h.ev.unbounded_send(Ev::Slept { id, title, uri });
    });
}

/// A new view for a tab that slept gets back what was kept; false when there was nothing (the
/// address is loaded as usual then).
pub(super) fn revive(host: &Rc<Host>, id: u64, view: &wk::WebView) -> bool {
    let Some(a) = host.asleep.borrow_mut().remove(&id) else { return false };
    view.set_zoom_level(a.zoom);
    view.set_is_muted(a.muted);
    let Some(state) = a.state else { return false };
    view.restore_session_state(&wk::WebViewSessionState::new(&state));
    let Some(item) = view.back_forward_list().and_then(|l| l.current_item()) else { return false };
    view.go_to_back_forward_list_item(&item);
    true
}
