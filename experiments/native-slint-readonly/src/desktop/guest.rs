//! Disposable runner only. Exercise the same host, controls and message thread.
use super::*;
use crate::{guest_clipboard::Sample, guest_editor::peer::Peer, guest_hotkey::send_chord};
use std::{cell::Cell, fs, time::Instant};
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

fn below_runner(runner: &Path, input: &Path) -> Result<PathBuf> {
    let root = input.canonicalize().map_err(|_| "guest path unavailable")?;
    let suffix = root.file_name().and_then(|s|s.to_str()).and_then(|s|s.strip_prefix("paste3000-native-desktop-")).ok_or("unexpected guest directory")?;
    if !input.is_absolute() || !root.is_dir() || root.parent() != Some(runner.canonicalize()?.as_path())
        || suffix.len()!=32 || !suffix.bytes().all(|b|b.is_ascii_hexdigit()) {
        return Err("guest directory boundary".into());
    }
    Ok(root)
}

pub(super) fn validated_root(input: &Path) -> Result<PathBuf> {
    crate::reader::require_guest()?;
    let runner = std::env::var_os("RUNNER_TEMP").ok_or("missing runner temp")?;
    below_runner(Path::new(&runner),input)
}

pub(super) struct Probe {
    timer: Timer,
    complete: Rc<Cell<bool>>,
}
impl Probe {
    pub(super) fn finish(self) -> Result<()> {
        self.timer.stop();
        if !self.complete.get() { return Err("desktop probe did not finish".into()); }
        Ok(())
    }
}

struct Driver {
    root: PathBuf,
    phase: u8,
    peer: Option<Peer>,
    recovered: bool,
    evidence: serde_json::Map<String, serde_json::Value>,
    seq: u32,
    started: Instant,
}

impl Driver {
    fn step(&mut self, panel: &DesktopPanel, host: &Shared) -> Result<bool> {
        if self.phase < 12 && self.started.elapsed() > Duration::from_secs(35) { return Err("desktop probe timed out".into()); }
        match self.phase {
            0 => {
                if !panel.window().is_visible() || panel.get_listening() || host.borrow().session.epoch != 0 { return Err("initial state".into()); }
                self.evidence.insert("captureOff".into(), (!panel.get_listening() && host.borrow().session.epoch == 0).into());
                let existing = host.borrow().store.page("",0)?;
                self.recovered = existing.1 == 1 && !panel.get_zh() && existing.0[0].1 == Sample::Alpha.text();
                if existing.1 != 0 && !self.recovered { return Err("unexpected history".into()); }
                if panel.get_zh() { panel.invoke_language(); }
                if host.borrow().store.chinese() { return Err("locale not persisted".into()); }
                panel.invoke_dismiss();
                let mut peer = Peer::start()?;
                peer.request("COPY_U")?;
                self.peer = Some(peer);
            }
            1 => {
                if host.borrow().received != 0 { return Err("capture not disabled".into()); }
                panel.invoke_capture();
                if !panel.get_listening() { return Err("listener unavailable".into()); }
                self.peer.as_mut().unwrap().request("COPY_A")?;
            }
            2 | 3 => {
                let received = host.borrow().received;
                if received < (self.phase-1) as usize { return Ok(false); }
                if received != (self.phase-1) as usize || host.borrow().store.page("",0)?.1 != 1 { return Err("deduplication failed".into()); }
                let peer = self.peer.as_mut().unwrap();
                if self.phase == 2 { peer.request("COPY_A")?; }
                else {
                    peer.request("SELECT")?;
                    send_chord(peer.target.root as HWND,peer.target.pid)?;
                }
            }
            4 => {
                if !focused(panel) || !panel.get_pasteable() { return Ok(false); }
                if !panel.get_search_focused() { return Err("search not focused after wake".into()); }
                panel.set_query("absent-token".into());
                panel.invoke_browse(0);
                if panel.get_entries().row_count() != 0 { return Err("unexpected search hit".into()); }
                panel.set_query("signal".into());
                panel.invoke_browse(0);
                let row = panel.get_entries().row_data(0).ok_or("missing search hit")?;
                if row.summary != Sample::Alpha.text() { return Err("unexpected search result".into()); }
                let key = row.key.clone();
                self.evidence.insert("searched".into(), (row.summary == Sample::Alpha.text()).into());
                panel.invoke_choose(key.clone());
                if panel.get_selection() != key { return Err("preedit needs a selected row".into()); }
                host.borrow_mut().session.set_preedit(true);
                panel.invoke_choose(key.clone());
                if !panel.get_selection().is_empty() { return Err("preedit selected a row".into()); }
                // Force a stale selection to exercise the independent paste guard as well.
                host.borrow_mut().session.selected = Some(key.to_string());
                let before = unsafe { GetClipboardSequenceNumber() };
                let target = host.borrow().session.target;
                panel.invoke_paste();
                let blocked = host.borrow().session.target == target && target.is_some() && panel.get_pasteable()
                    && panel.window().is_visible() && host.borrow().pasted == 0
                    && before == unsafe { GetClipboardSequenceNumber() };
                if !blocked { return Err("preedit triggered paste".into()); }
                self.evidence.insert("preeditBlocked".into(), blocked.into());
                host.borrow_mut().session.set_preedit(false);
                panel.invoke_choose(key);
                send_chord(hwnd(panel).ok_or("panel HWND unavailable")?, std::process::id())?;
            }
            5 => {
                if host.borrow().refocused == 0 { return Ok(false); }
                let preserved = panel.get_pasteable() && panel.get_query() == "signal" && !panel.get_selection().is_empty()
                    && host.borrow().session.target.is_some() && panel.get_search_focused();
                if !preserved { return Err("repeated hotkey lost state".into()); }
                self.evidence.insert("repeatHotkey".into(), preserved.into());
                let before = unsafe { GetClipboardSequenceNumber() };
                panel.invoke_copy();
                self.seq = unsafe { GetClipboardSequenceNumber() };
                if before == self.seq || host.borrow().copied != 1 { return Err("copy failed".into()); }
            }
            6 => {
                if host.borrow().received != 2 { return Err("writeback loop".into()); }
                panel.invoke_paste();
            }
            7 => {
                if host.borrow().pasted != 1 { return Ok(false); }
                let peer = self.peer.as_mut().unwrap();
                peer.request("CHECK_A")?;
                if host.borrow().received != 2 { return Err("paste loop".into()); }
                send_chord(peer.target.root as HWND,peer.target.pid)?;
            }
            8 => {
                if !focused(panel) || !panel.get_pasteable() { return Ok(false); }
                let row = panel.get_entries().row_data(0).ok_or("missing selection")?;
                panel.invoke_choose(row.key);
                if panel.get_selection().is_empty() { return Err("no selected row".into()); }
                self.seq = unsafe { GetClipboardSequenceNumber() };
                self.peer.as_mut().unwrap().restore()?;
            }
            9 => {
                if panel.get_pasteable() || focused(panel) { return Ok(false); }
                panel.invoke_paste();
                if self.seq != unsafe { GetClipboardSequenceNumber() } || host.borrow().pasted != 1 { return Err("paste after blur".into()); }
                self.evidence.insert("cancelled".into(), (self.seq == unsafe { GetClipboardSequenceNumber() }
                    && host.borrow().pasted == 1 && host.borrow().session.target.is_none()).into());
                panel.invoke_capture();
                if panel.get_listening() || host.borrow().received != 2 { return Err("unexpected writeback".into()); }
                self.seq = unsafe { GetClipboardSequenceNumber() };
                self.peer.as_mut().unwrap().request("COPY_U")?;
            }
            10 => {
                // A distinct copy must occur while paused, without changing the stored row.
                let (rows, count) = host.borrow().store.page("", 0)?;
                if self.seq == unsafe { GetClipboardSequenceNumber() } || panel.get_listening()
                    || host.borrow().received != 2 || count != 1 || rows.len() != 1
                    || rows[0].1 != Sample::Alpha.text() {
                    return Err("unexpected capture after pause".into());
                }
                self.peer.take().unwrap().close()?;
                show(panel,host,None)?;
            }
            11 => {
                if !panel.window().is_visible() || panel.get_entries().row_count()!=1 { return Err("panel not restored".into()); }
                if !panel.get_search_focused() { return Err("search not focused after reopen".into()); }
                let h = host.borrow();
                let mut evidence = self.evidence.clone();
                for (name, value) in [
                    ("ignoredAfterPause", !panel.get_listening() && h.received == 2),
                    ("captured", h.received >= 1), ("deduplicated", h.received == 2 && h.store.page("", 0)?.1 == 1),
                    ("copied", h.copied == 1), ("pasted", h.pasted == 1), ("writebackSuppressed", h.received == 2),
                    ("localeSaved", !h.store.chinese()), ("visible", panel.window().is_visible()),
                    ("searchFocused", panel.get_search_focused()), ("recovered", self.recovered),
                ] { evidence.insert(name.into(), value.into()); }
                evidence.insert("count".into(), panel.get_entries().row_count().into());
                let tmp = self.root.join("ready.tmp");
                fs::write(&tmp,serde_json::to_vec(&evidence)?)?;
                fs::rename(tmp,self.root.join("ready.json"))?;
            }
            _ => return Ok(self.root.join("stop").is_file()),
        }
        self.phase += 1;
        Ok(false)
    }
}

pub(super) fn start(p: &DesktopPanel, host: &Shared, root: PathBuf) -> Result<Probe> {
    crate::reader::require_guest()?;
    let timer = Timer::default();
    let weak = p.as_weak();
    let shared = host.clone();
    let complete = Rc::new(Cell::new(false));
    let done = complete.clone();
    let driver = RefCell::new(Driver { root, phase:0, peer:None, recovered:false, evidence:Default::default(), seq:0, started:Instant::now() });
    timer.start(slint::TimerMode::Repeated,Duration::from_millis(150),move || {
        let Some(p) = weak.upgrade() else { return };
        let mut state = driver.borrow_mut();
        match state.step(&p,&shared) {
            Ok(false) => (),
            Ok(true) => { done.set(true); p.invoke_exit_app(); },
            Err(_) => {
                eprintln!("DESKTOP_STAGE {}",state.phase);
                if state.phase == 7 {
                    let editor = state.peer.as_ref().is_some_and(|peer| peer.target.focused());
                    eprintln!("DESKTOP_PASTE hidden={} original={} delivered={}",
                        !p.window().is_visible(), editor, shared.borrow().pasted == 1);
                }
                p.invoke_exit_app();
            }
        }
    });
    Ok(Probe {timer,complete})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guest_rejects_foreign_and_nested_directories() {
        let dir = tempfile::tempdir().unwrap();
        let name = "paste3000-native-desktop-0123456789abcdef0123456789abcdef";
        let base = dir.path();
        let child = base.join(name);
        std::fs::create_dir(&child).unwrap();
        assert!(below_runner(base, &child).is_ok());
        assert!(below_runner(base, base).is_err());
        let unknown = base.join("user-profile");
        std::fs::create_dir(&unknown).unwrap();
        assert!(below_runner(base, &unknown).is_err());
        let nested = unknown.join(name);
        std::fs::create_dir(&nested).unwrap();
        assert!(below_runner(base, &nested).is_err());
    }
}
