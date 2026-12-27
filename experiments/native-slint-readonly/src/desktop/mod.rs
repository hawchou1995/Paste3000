//! Explicit native application. The default Tauri binary never calls this path.
mod guest;
mod panel;
mod platform;
mod session;
mod store;

use panel::{DesktopPanel, Entry};
use platform::{Event, Platform, Target};
use session::Session;
use slint::{
    winit_030::{winit::{event::{Ime, WindowEvent}, raw_window_handle::{HasWindowHandle, RawWindowHandle}}, EventResult, WinitWindowAccessor},
    ComponentHandle, Model, ModelRc, Timer,
};
use std::{cell::RefCell, error::Error, path::{Path, PathBuf}, rc::Rc,
    sync::{atomic::{AtomicU64, Ordering}, mpsc, Arc}, time::Duration};
use store::Store;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible,
            SetForegroundWindow,
        },
    },
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Host {
    store: Store,
    platform: Platform,
    session: Session<Target>,
    epoch: Arc<AtomicU64>,
    refocused: usize,
    received: usize,
    copied: usize,
    pasted: usize,
}

type Shared = Rc<RefCell<Host>>;

fn hwnd(panel: &DesktopPanel) -> Option<HWND> {
    panel.window().with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }).flatten()
}

fn focused(panel: &DesktopPanel) -> bool {
    hwnd(panel).is_some_and(|h| unsafe { IsWindowVisible(h) != 0 && GetForegroundWindow() == h })
}

fn composing(panel: &DesktopPanel) -> bool {
    hwnd(panel).is_some_and(platform::ime_composing)
}

/// Raise the panel and move Slint's keyboard focus into the real search field.
fn activate(panel: &DesktopPanel) {
    if let Some(window) = hwnd(panel) {
        unsafe {
            let foreground = GetForegroundWindow();
            let mut pid = 0u32;
            let target = if foreground.is_null() {
                0
            } else {
                GetWindowThreadProcessId(foreground, &mut pid)
            };
            let current = GetCurrentThreadId();
            let attached = target != 0
                && target != current
                && AttachThreadInput(current, target, 1) != 0;
            SetForegroundWindow(window);
            BringWindowToTop(window);
            SetFocus(window);
            if attached {
                AttachThreadInput(current, target, 0);
            }
        }
    }
    panel.invoke_focus_search();
}

fn status(p: &DesktopPanel, zh: &str, en: &str) {
    p.set_status(if p.get_zh() { zh } else { en }.into());
}

fn refresh(p: &DesktopPanel, h: &mut Host, offset: i64) {
    h.session.navigate(offset);
    p.set_selection("".into());
    let Ok((rows,total)) = h.store.page(p.get_query().as_str(), h.session.offset) else {
        p.set_entries(ModelRc::default());
        p.set_previous(false);
        p.set_more(false);
        p.set_range("".into());
        status(p, "无法读取历史，请检查搜索内容", "History unavailable. Check the search text.");
        return;
    };
    let start = h.session.offset;
    let end = start + rows.len() as i64;
    p.set_more(end < total && end <= 20_000);
    p.set_previous(start > 0);
    p.set_range(if total == 0 { "0 / 0".into() } else { format!("{}–{} / {}",start+1,end,total).into() });
    let model: Vec<Entry> = rows.into_iter().map(|(key,summary)| Entry { key:key.into(), summary:summary.replace(['\r','\n']," ").into() }).collect();
    p.set_entries(ModelRc::from(model.as_slice()));
}

fn show(p: &DesktopPanel, host: &Shared, target: Option<Target>) -> Result<()> {
    let mut h = host.borrow_mut();
    h.session.wake(target);
    p.set_pasteable(target.is_some());
    p.set_query("".into());
    refresh(p, &mut h, 0);
    status(p, "Ctrl + Shift + F8 唤出 · 关闭窗口后驻留托盘", "Ctrl + Shift + F8 to show · Close to keep running");
    drop(h);
    p.show()?;
    activate(p);
    Ok(())
}

fn dismiss(p: &DesktopPanel, host: &Shared) {
    host.borrow_mut().session.cancel();
    p.set_pasteable(false);
    p.set_selection("".into());
    let _ = p.hide();
}

fn toggle(p: &DesktopPanel, h: &mut Host) {
    let result = h.session.change_capture(&h.epoch, |enable| h.platform.capture(enable));
    let enabled = h.session.accepts(h.session.epoch);
    p.set_listening(enabled);
    if result.is_err() {
        status(p,"无法切换记录，请退出后重试", "Capture unavailable. Restart to retry.");
    } else if enabled {
        status(p,"记录已开启", "Capture enabled");
    } else {
        status(p,"记录已暂停", "Capture paused");
    }
}

fn paste(p: &DesktopPanel, host: &Shared) {
    if composing(p) {
        host.borrow_mut().session.select("", &[]);
        p.set_selection("".into());
        return;
    }
    let mut h = host.borrow_mut();
    if h.session.preedit() {
        return;
    }
    let revision = h.session.revision;
    let choice = h.session.take_paste(focused(p));
    drop(h);
    p.set_pasteable(false);
    p.set_selection("".into());
    let Some((target, id)) = choice else { return };
    let Ok(text) = host.borrow().store.resolve(&id) else {
        status(p, "所选文本已不可用", "Selected text is unavailable");
        return;
    };
    if !focused(p) || composing(p) || p.hide().is_err() {
        return;
    }
    // Never force another process to the foreground. Only the same editor
    // restored automatically by Windows is allowed to receive a paste.
    let weak = p.as_weak();
    let weak_host = Rc::downgrade(host);
    Timer::single_shot(Duration::from_millis(45), move || {
        let Some(p) = weak.upgrade() else { return };
        if p.window().is_visible() {
            return;
        }
        let Some(host) = weak_host.upgrade() else { return };
        let mut h = host.borrow_mut();
        if h.session.revision != revision {
            return;
        }
        if target.foreground() && h.platform.paste(target, &text).is_ok() {
            h.pasted += 1;
        } else {
            status(&p, "已取消粘贴，原编辑框不可用", "Paste cancelled. Original editor unavailable.");
        }
    });
}

fn bind(p: &DesktopPanel, host: &Shared, rx: mpsc::Receiver<(u64,Event)>) {
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_dispatch(move || {
        let Some(p) = weak.upgrade() else { return };
        for (epoch,event) in rx.try_iter() {
            match event {
                Event::Text(text) => {
                    let mut h = shared.borrow_mut();
                    if !h.session.accepts(epoch) { continue; }
                    h.received += 1;
                    if h.store.capture(&text).is_ok() {
                        refresh(&p, &mut h, 0);
                    } else {
                        status(&p, "此条未保存", "Item was not saved");
                    }
                }
                Event::Refocus => {
                    if focused(&p) {
                        shared.borrow_mut().refocused += 1;
                        if !composing(&p) && !shared.borrow().session.preedit() { p.invoke_focus_search(); }
                    }
                }
                Event::Wake(t) => { let _ = show(&p,&shared,Some(t)); }
                Event::Show => { let _ = show(&p,&shared,None); }
                Event::Exit => { let _ = slint::quit_event_loop(); break; }
            }
        }
    });
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_capture(move || if let Some(p) = weak.upgrade() { toggle(&p, &mut shared.borrow_mut()); });
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_language(move || if let Some(p) = weak.upgrade() {
        let mut h = shared.borrow_mut();
        if h.store.set_chinese(!p.get_zh()).is_ok() {
            p.set_zh(h.store.chinese());
            status(&p,"语言已保存", "Language saved");
        } else { status(&p, "语言未保存", "Language was not saved"); }
    });
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_browse(move |direction| if let Some(p) = weak.upgrade() {
        let mut h = shared.borrow_mut();
        let next = match direction {
            -1 if p.get_previous() => h.session.offset-20,
            1 if p.get_more() => h.session.offset+20,
            0 => 0,
            _ => return,
        };
        refresh(&p, &mut h, next);
    });
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_choose(move |id| if let Some(p) = weak.upgrade() {
        if composing(&p) {
            shared.borrow_mut().session.select("", &[]);
            p.set_selection("".into());
            return;
        }
        let keys = p.get_entries().iter().map(|r|r.key).collect::<Vec<_>>();
        let visible = keys.iter().map(|k|k.as_str()).collect::<Vec<_>>();
        let mut h = shared.borrow_mut();
        if h.session.preedit() {
            drop(h);
            p.set_selection("".into());
            return;
        }
        h.session.select(id.as_str(),&visible);
        p.set_selection(h.session.selected.as_deref().unwrap_or_default().into());
    });
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_copy(move || if let Some(p) = weak.upgrade() {
        if composing(&p) {
            return;
        }
        let mut h = shared.borrow_mut();
        if h.session.preedit() {
            return;
        }
        let Some(id) = h.session.selected.as_deref() else { return };
        if h.store.resolve(id).and_then(|s| h.platform.copy(&s)).is_ok() {
            h.copied += 1;
            status(&p,"已复制", "Copied");
        } else { status(&p, "复制失败", "Copy failed"); }
    });
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_paste(move || if let Some(p) = weak.upgrade() { paste(&p,&shared); });
    let weak = p.as_weak();
    let shared = host.clone();
    p.on_dismiss(move || if let Some(p) = weak.upgrade() { dismiss(&p,&shared); });
    p.on_exit_app(|| { let _ = slint::quit_event_loop(); });
    let weak = p.as_weak();
    let shared = host.clone();
    p.window().on_close_requested(move || {
        shared.borrow_mut().session.cancel();
        if let Some(p) = weak.upgrade() {
            p.set_pasteable(false);
            p.set_selection("".into());
        }
        slint::CloseRequestResponse::HideWindow
    });
    let weak = p.as_weak();
    let shared = host.clone();
    p.window().on_winit_window_event(move |_,event| {
        match event {
            WindowEvent::Focused(false) => {
                shared.borrow_mut().session.blur();
                if let Some(p) = weak.upgrade() {
                    p.set_pasteable(false);
                    p.set_selection("".into());
                }
            }
            WindowEvent::Focused(true) => {
                if let Some(p) = weak.upgrade() {
                    if p.window().is_visible() {
                        p.invoke_focus_search();
                    }
                }
            }
            WindowEvent::Ime(ime) => {
                let active = matches!(ime, Ime::Preedit(text, _) if !text.is_empty());
                shared.borrow_mut().session.set_preedit(active);
                if active {
                    if let Some(p) = weak.upgrade() {
                        p.set_selection("".into());
                    }
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

pub(crate) fn run(guest_root: Option<&Path>) -> Result<()> {
    let parent = match guest_root {
        Some(root) => guest::validated_root(root)?,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("local app data unavailable")?),
    };
    let store = match Store::open(&parent.join("Paste3000-Native")) {
        Ok(store) => store,
        Err(_) if guest_root.is_some() => std::process::exit(32),
        Err(_) => return Err("Native profile locked or invalid. No fallback profile was opened.".into()),
    };
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into()).select()?;
    let panel = DesktopPanel::new()?;
    panel.set_zh(store.chinese());
    let weak = panel.as_weak();
    let epoch = Arc::new(AtomicU64::new(0));
    let stamp = epoch.clone();
    let (tx,rx) = mpsc::channel();
    let platform = Platform::start(move |event| {
        if tx.send((stamp.load(Ordering::Acquire),event)).is_ok() {
            let _ = weak.upgrade_in_event_loop(|p|p.invoke_dispatch());
        }
    }).map_err(|_| "Native tray or Ctrl + Shift + F8 unavailable")?;
    let host = Rc::new(RefCell::new(Host { store, platform, epoch, session:Session::default(), refocused:0, received:0, copied:0, pasted:0 }));
    bind(&panel,&host,rx);
    show(&panel,&host,None)?;
    let probe = if guest_root.is_some() { Some(guest::start(&panel,&host,parent)?) } else { None };
    let loop_result = slint::run_event_loop_until_quit();
    let probe_result = match probe { Some(probe) => probe.finish(), None => Ok(()) };
    // Drop callbacks and timers before the host so the platform thread and the
    // exclusive store are released before this function returns.
    drop(panel);
    drop(host);
    loop_result?;
    probe_result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn exit_releases_panel_callbacks_before_host_and_paste_timer_is_weak() {
        let source = include_str!("mod.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        let exit = production.split("let loop_result").nth(1).unwrap();
        let panel = exit.find("drop(panel);").unwrap();
        let host = exit.find("drop(host);").unwrap();
        assert!(panel < host);
        assert!(production.contains("let weak_host = Rc::downgrade(host);"));
    }
}
