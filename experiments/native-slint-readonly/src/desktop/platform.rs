#![cfg(windows)]
//! Explicit opt-in Windows desktop platform adapter for the Slint clipboard manager.
//!
//! One message thread owns the fixed Ctrl+Shift+F8 hotkey, a hidden message window,
//! the tray icon and an initially disabled clipboard format listener. Nothing is
//! read from the clipboard at startup or when monitoring is enabled; only updates
//! delivered after the user enables monitoring are considered. Clipboard text is
//! never logged or retained. The original foreground focus identity is captured on
//! each hotkey wake and must still match exactly before a bounded WM_PASTE is sent
//! to a recognized edit control. No global keyboard input is ever synthesized.

use std::{
    cell::RefCell,
    collections::VecDeque,
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, GlobalFree, ERROR_CLASS_ALREADY_EXISTS, HANDLE, HGLOBAL, HINSTANCE, HWND,
        LPARAM, LRESULT, WPARAM,
    },
    System::{
        DataExchange::{
            AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats,
            GetClipboardData, GetClipboardFormatNameW, GetClipboardOwner,
            GetClipboardSequenceNumber, OpenClipboard, RemoveClipboardFormatListener,
            SetClipboardData,
        },
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    },
    UI::{
        Input::Ime::{ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR},
        Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_F8,
        },
        Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
            NOTIFYICONDATAW,
        },
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor,
            GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetMessageW,
            GetWindowThreadProcessId, IsWindow, IsWindowVisible, LoadIconW, PeekMessageW,
            PostMessageW, RegisterClassW, SendMessageTimeoutW, TranslateMessage, GA_ROOT,
            GUITHREADINFO, IDI_APPLICATION, MSG, PM_REMOVE, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT,
            WM_CONTEXTMENU, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_PASTE, WM_RBUTTONUP, WNDCLASSW,
        },
    },
};

const MAX_TEXT_BYTES: usize = 4096;
const MAX_CLIPBOARD_FORMATS: usize = 64;
const MAX_CLIPBOARD_GLOBAL_BYTES: usize = 1024 * 1024;
const PASTE_TIMEOUT_MS: u32 = 2000;
const CLIPBOARD_RETRY_MS: u64 = 200;

const CF_TEXT_FORMAT: u32 = 1;
const CF_OEMTEXT_FORMAT: u32 = 7;
const CF_UNICODETEXT_FORMAT: u32 = 13;
const CF_LOCALE_FORMAT: u32 = 16;
const CF_REGISTERED_FORMAT_START: u32 = 0xC000;

const GMEM_MOVEABLE: u32 = 0x0002;
const GMEM_ZEROINIT: u32 = 0x0040;

const HOTKEY_ID: i32 = 0x5042;
const TRAY_ID: u32 = 1;
const WM_TRAY: u32 = 0x8000 + 1;
const WM_APP_COMMAND: u32 = 0x8000 + 2;
const WM_APP_SHUTDOWN: u32 = 0x8000 + 3;
const WM_CLIPBOARDUPDATE_MSG: u32 = 0x031D;

const PROTECTED_FORMAT_NAMES: [&str; 4] = [
    "ExcludeClipboardContentFromMonitorProcessing",
    "CanIncludeInClipboardHistory",
    "CanUploadToCloudClipboard",
    "Clipboard Viewer Ignore",
];

/// Original foreground focus identity captured before the panel activates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
    root: usize,
    focus: usize,
    pid: u32,
    thread: u32,
    seq: u64,
}

impl Target {
    pub(super) fn foreground(self) -> bool {
        target_matches(self, live_focus(), unsafe { GetCurrentProcessId() })
    }
}

pub(super) enum Event {
    Refocus,
    Wake(Target),
    Text(String),
    Show,
    Exit,
}

pub(super) struct Platform {
    hwnd: Arc<AtomicIsize>,
    thread_id: u32,
    queue: Arc<Mutex<VecDeque<QueuedCommand>>>,
    next_id: AtomicU64,
    thread: Mutex<Option<JoinHandle<()>>>,
}

type Reply = mpsc::SyncSender<Result<(), String>>;

enum Command {
    Capture(bool),
    Copy(String),
    Paste(Target, String),
}

struct QueuedCommand {
    id: u64,
    cancelled: Arc<AtomicBool>,
    command: Command,
    reply: Reply,
}

impl Platform {
    pub(super) fn start(callback: impl Fn(Event) + Send + 'static) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let thread_slot = Arc::clone(&hwnd_slot);
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let thread_queue = Arc::clone(&queue);
        let handle = thread::Builder::new()
            .name("paste3000-desktop-platform".to_string())
            .spawn(move || message_thread(Box::new(callback), ready_tx, thread_slot, thread_queue))
            .map_err(|error| format!("failed to spawn desktop platform thread: {error}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(thread_id)) => Ok(Self {
                hwnd: hwnd_slot,
                thread_id,
                queue,
                next_id: AtomicU64::new(1),
                thread: Mutex::new(Some(handle)),
            }),
            Ok(Err(error)) => {
                let _ = handle.join();
                Err(error)
            }
            Err(_) => {
                hwnd_slot.store(0, Ordering::Release);
                Err("desktop platform thread did not become ready".to_string())
            }
        }
    }

    pub(super) fn capture(&self, enabled: bool) -> Result<(), String> {
        self.send(Command::Capture(enabled))
    }

    pub(super) fn copy(&self, text: &str) -> Result<(), String> {
        validate_text(text).map_err(str::to_string)?;
        self.send(Command::Copy(text.to_string()))
    }

    pub(super) fn paste(&self, target: Target, text: &str) -> Result<(), String> {
        validate_text(text).map_err(str::to_string)?;
        self.send(Command::Paste(target, text.to_string()))
    }

    fn send(&self, command: Command) -> Result<(), String> {
        if unsafe { GetCurrentThreadId() } == self.thread_id {
            return STATE.with(|slot| match slot.try_borrow_mut() {
                Ok(mut guard) => match guard.as_deref_mut() {
                    Some(state) => state.execute(command),
                    None => Err("desktop platform is not running".to_string()),
                },
                Err(_) => Err("desktop platform is busy".to_string()),
            });
        }
        let hwnd = self.hwnd.load(Ordering::Acquire) as HWND;
        if hwnd.is_null() {
            return Err("desktop platform is not running".to_string());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let cancelled = Arc::new(AtomicBool::new(false));
        let (reply, response) = mpsc::sync_channel(1);
        {
            let mut queue = self
                .queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            queue.push_back(QueuedCommand {
                id,
                cancelled: Arc::clone(&cancelled),
                command,
                reply,
            });
        }
        if unsafe { PostMessageW(hwnd, WM_APP_COMMAND, 0, 0) } == 0 {
            cancel_queued(&self.queue, id, &cancelled);
            return Err("desktop platform message thread unavailable".to_string());
        }
        match response.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                cancel_queued(&self.queue, id, &cancelled);
                Err("desktop platform request timed out".to_string())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("desktop platform stopped".to_string()),
        }
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        self.queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        let hwnd = self.hwnd.load(Ordering::Acquire) as HWND;
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, WM_APP_SHUTDOWN, 0, 0) };
        }
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(handle) = handle {
            if unsafe { GetCurrentThreadId() } != self.thread_id {
                let _ = handle.join();
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Box<ThreadState>>> = const { RefCell::new(None) };
    static CALLBACK: RefCell<Option<Box<dyn Fn(Event) + Send + 'static>>> = const { RefCell::new(None) };
}

struct ThreadState {
    hwnd: HWND,
    own_pid: u32,
    hotkey_registered: bool,
    tray_added: bool,
    capture_enabled: bool,
    listener_added: bool,
    own_write: Option<u32>,
    last_seq: u32,
    next_target_seq: u64,
    current_target: Option<Target>,
    shutdown: bool,
    events: VecDeque<Event>,
    queue: Arc<Mutex<VecDeque<QueuedCommand>>>,
}

impl ThreadState {
    fn execute(&mut self, command: Command) -> Result<(), String> {
        match command {
            Command::Capture(enabled) => self.set_capture(enabled),
            Command::Copy(text) => self.copy(&text),
            Command::Paste(target, text) => self.paste(target, &text),
        }
    }

    fn set_capture(&mut self, enabled: bool) -> Result<(), String> {
        if enabled {
            if self.capture_enabled {
                return Ok(());
            }
            discard_pending_captures(&mut self.events);
            if !self.listener_added {
                if unsafe { AddClipboardFormatListener(self.hwnd) } == 0 {
                    return Err(format!(
                        "AddClipboardFormatListener failed: {}",
                        unsafe { GetLastError() }
                    ));
                }
                self.listener_added = true;
            }
            self.capture_enabled = true;
            self.own_write = None;
            // Discard pre-opt-in notifications. Never read the existing clipboard contents.
            let mut stale: MSG = unsafe { std::mem::zeroed() };
            while unsafe {
                PeekMessageW(
                    &mut stale,
                    self.hwnd,
                    WM_CLIPBOARDUPDATE_MSG,
                    WM_CLIPBOARDUPDATE_MSG,
                    PM_REMOVE,
                )
            } != 0
            {}
            self.last_seq = unsafe { GetClipboardSequenceNumber() };
        } else {
            if !self.capture_enabled && !self.listener_added {
                return Ok(());
            }
            self.capture_enabled = false;
            discard_pending_captures(&mut self.events);
            if self.listener_added {
                if unsafe { RemoveClipboardFormatListener(self.hwnd) } == 0 {
                    return Err(format!(
                        "RemoveClipboardFormatListener failed: {}",
                        unsafe { GetLastError() }
                    ));
                }
                self.listener_added = false;
            }
            self.own_write = None;
        }
        Ok(())
    }

    fn on_hotkey(&mut self) {
        let foreground = unsafe { GetForegroundWindow() };
        let mut foreground_pid = 0;
        if !foreground.is_null() { unsafe { GetWindowThreadProcessId(foreground, &mut foreground_pid) }; }
        if foreground_pid == self.own_pid {
            self.events.push_back(Event::Refocus);
            return;
        }
        let Some((root, focus, pid, thread)) = focus_snapshot() else {
            self.current_target = None;
            self.events.push_back(Event::Show);
            return;
        };
        let seq = self.next_target_seq.wrapping_add(1).max(1);
        self.next_target_seq = seq;
        let target = Target {
            root,
            focus,
            pid,
            thread,
            seq,
        };
        self.current_target = Some(target);
        self.events.push_back(Event::Wake(target));
    }

    fn on_clipboard_update(&mut self) {
        if !self.capture_enabled {
            return;
        }
        let seq = unsafe { GetClipboardSequenceNumber() };
        let owner = unsafe { GetClipboardOwner() };
        let mut owner_pid = 0u32;
        if !owner.is_null() {
            unsafe { GetWindowThreadProcessId(owner, &mut owner_pid) };
        }
        match clipboard_update_decision(
            true,
            seq,
            self.last_seq,
            owner as usize,
            owner_pid,
            self.hwnd as usize,
            self.own_pid,
            self.own_write,
        ) {
            UpdateDecision::Ignore => {}
            UpdateDecision::Suppressed => {
                self.last_seq = seq;
                if self.own_write == Some(seq) {
                    self.own_write = None;
                }
            }
            UpdateDecision::Read => {
                self.last_seq = seq;
                if let Some(text) = read_plain_text(self.hwnd, seq) {
                    self.events.push_back(Event::Text(text));
                }
            }
        }
    }

    fn copy(&mut self, text: &str) -> Result<(), String> {
        self.write_clipboard(text).map(|_| ())
    }

    fn write_clipboard(&mut self, text: &str) -> Result<u32, String> {
        validate_text(text).map_err(str::to_string)?;
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = units.len() * 2;
        if bytes == 0 || bytes > (MAX_TEXT_BYTES + 1) * 2 {
            return Err("text exceeds clipboard bound".to_string());
        }
        open_clipboard_with_timeout(self.hwnd)?;
        let open = ClipboardOpenGuard;
        if unsafe { EmptyClipboard() } == 0 {
            return Err("EmptyClipboard failed".to_string());
        }
        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes) };
        if hglobal.is_null() {
            return Err("GlobalAlloc failed".to_string());
        }
        let mut memory = GlobalMemGuard {
            handle: hglobal,
            owned: true,
        };
        let locked = unsafe { GlobalLock(hglobal) };
        if locked.is_null() {
            return Err("GlobalLock failed".to_string());
        }
        {
            let _lock = GlobalLockGuard { handle: hglobal };
            unsafe {
                std::slice::from_raw_parts_mut(locked.cast::<u16>(), units.len())
                    .copy_from_slice(&units);
            }
        }
        if unsafe { SetClipboardData(CF_UNICODETEXT_FORMAT, hglobal as HANDLE) }.is_null() {
            return Err("SetClipboardData failed".to_string());
        }
        memory.disarm();
        drop(open);
        let owner = unsafe { GetClipboardOwner() };
        let seq = unsafe { GetClipboardSequenceNumber() };
        if owner != self.hwnd || seq == 0 {
            return Err("clipboard ownership lost at write completion".to_string());
        }
        self.own_write = Some(seq);
        Ok(seq)
    }

    fn clipboard_is_ours(&self, seq: u32) -> bool {
        seq != 0
            && unsafe { GetClipboardOwner() == self.hwnd && GetClipboardSequenceNumber() == seq }
    }

    fn paste(&mut self, target: Target, text: &str) -> Result<(), String> {
        validate_text(text).map_err(str::to_string)?;
        if !target_ready(target, self.current_target, live_focus(), self.own_pid) {
            self.current_target = None;
            return Err("paste target does not match restored focus".to_string());
        }
        self.current_target = None;
        let seq = self.write_clipboard(text)?;
        if !self.clipboard_is_ours(seq) {
            return Err("clipboard changed before paste".to_string());
        }
        if !target_matches(target, live_focus(), self.own_pid) {
            return Err("paste target changed before send".to_string());
        }
        let mut result = 0usize;
        let delivered = unsafe {
            SendMessageTimeoutW(
                target.focus as HWND,
                WM_PASTE,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                PASTE_TIMEOUT_MS,
                &mut result,
            )
        };
        if delivered == 0 {
            return Err("WM_PASTE was not delivered".to_string());
        }
        if !self.clipboard_is_ours(seq) {
            return Err("clipboard changed during paste".to_string());
        }
        if !target_matches(target, live_focus(), self.own_pid) {
            return Err("paste target changed after send".to_string());
        }
        Ok(())
    }
}

fn message_thread(
    callback: Box<dyn Fn(Event) + Send + 'static>,
    ready: mpsc::SyncSender<Result<u32, String>>,
    hwnd_slot: Arc<AtomicIsize>,
    queue: Arc<Mutex<VecDeque<QueuedCommand>>>,
) {
    CALLBACK.with(|slot| *slot.borrow_mut() = Some(callback));
    let instance = unsafe { GetModuleHandleW(ptr::null()) } as HINSTANCE;
    if instance.is_null() {
        let _ = ready.send(Err("GetModuleHandleW failed".to_string()));
        return;
    }
    let class_name = wide("Paste3000DesktopPlatform");
    let window_name = wide("Paste3000DesktopPlatform");
    unsafe {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.lpszClassName = class_name.as_ptr();
        if RegisterClassW(&wc) == 0 {
            let code = GetLastError();
            if code != ERROR_CLASS_ALREADY_EXISTS {
                let _ = ready.send(Err(format!("RegisterClassW failed: {code}")));
                return;
            }
        }
    }
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        let code = unsafe { GetLastError() };
        let _ = ready.send(Err(format!("CreateWindowExW failed: {code}")));
        return;
    }
    if unsafe {
        RegisterHotKey(
            hwnd,
            HOTKEY_ID,
            MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT,
            VK_F8 as u32,
        )
    } == 0
    {
        let code = unsafe { GetLastError() };
        unsafe { DestroyWindow(hwnd) };
        let _ = ready.send(Err(format!("RegisterHotKey failed: {code}")));
        return;
    }
    if !add_tray(hwnd) {
        let code = unsafe { GetLastError() };
        unsafe {
            UnregisterHotKey(hwnd, HOTKEY_ID);
            DestroyWindow(hwnd);
        }
        let _ = ready.send(Err(format!("tray icon registration failed: {code}")));
        return;
    }
    let own_pid = unsafe { GetCurrentProcessId() };
    STATE.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(ThreadState {
            hwnd,
            own_pid,
            hotkey_registered: true,
            tray_added: true,
            capture_enabled: false,
            listener_added: false,
            own_write: None,
            last_seq: 0,
            next_target_seq: 0,
            current_target: None,
            shutdown: false,
            events: VecDeque::new(),
            queue,
        }));
    });
    hwnd_slot.store(hwnd as isize, Ordering::Release);
    let thread_id = unsafe { GetCurrentThreadId() };
    if ready.send(Ok(thread_id)).is_err() {
        let state = STATE.with(|slot| slot.borrow_mut().take());
        if let Some(state) = state {
            cleanup_state(&state);
        }
        hwnd_slot.store(0, Ordering::Release);
        return;
    }
    loop {
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        let got = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
        if got <= 0 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drain_events();
        let stop = STATE.with(|slot| match slot.try_borrow() {
            Ok(guard) => guard.as_ref().is_some_and(|state| state.shutdown),
            Err(_) => false,
        });
        if stop {
            break;
        }
        process_commands();
        drain_events();
    }
    let state = STATE.with(|slot| slot.borrow_mut().take());
    if let Some(state) = state {
        cleanup_state(&state);
    }
    hwnd_slot.store(0, Ordering::Release);
    CALLBACK.with(|slot| {
        slot.borrow_mut().take();
    });
}

fn cleanup_state(state: &ThreadState) {
    state
        .queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    if state.listener_added {
        unsafe { RemoveClipboardFormatListener(state.hwnd) };
    }
    if state.hotkey_registered {
        unsafe { UnregisterHotKey(state.hwnd, HOTKEY_ID) };
    }
    if state.tray_added {
        remove_tray(state.hwnd);
    }
    unsafe { DestroyWindow(state.hwnd) };
}

/// Pausing or resuming must not let a clipboard event queued earlier become
/// visible after capture is turned back on. Non-capture events are preserved.
fn discard_pending_captures(events: &mut VecDeque<Event>) {
    events.retain(|event| !matches!(event, Event::Text(_)));
}

fn cancel_queued(queue: &Mutex<VecDeque<QueuedCommand>>, id: u64, cancelled: &AtomicBool) {
    cancelled.store(true, Ordering::Release);
    let mut guard = queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(index) = guard.iter().position(|item| item.id == id) {
        guard.remove(index);
    }
}

fn pop_ready(queue: &Mutex<VecDeque<QueuedCommand>>) -> Option<QueuedCommand> {
    let mut guard = queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    loop {
        let item = guard.pop_front()?;
        if !item.cancelled.load(Ordering::Acquire) {
            return Some(item);
        }
    }
}

fn process_commands() {
    loop {
        let item = STATE.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return None;
            };
            let Some(state) = guard.as_deref_mut() else {
                return None;
            };
            pop_ready(&state.queue)
        });
        let Some(item) = item else {
            break;
        };
        let result = STATE.with(|slot| match slot.try_borrow_mut() {
            Ok(mut guard) => match guard.as_deref_mut() {
                Some(state) => state.execute(item.command),
                None => Err("desktop platform is not running".to_string()),
            },
            Err(_) => Err("desktop platform is busy".to_string()),
        });
        let _ = item.reply.send(result);
    }
}

fn state_do(f: impl FnOnce(&mut ThreadState)) {
    STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_deref_mut() {
                f(state);
            }
        }
    });
}

fn drain_events() {
    loop {
        let event = STATE.with(|slot| match slot.try_borrow_mut() {
            Ok(mut guard) => guard.as_mut().and_then(|state| state.events.pop_front()),
            Err(_) => None,
        });
        let Some(event) = event else {
            break;
        };
        let callback = CALLBACK.with(|slot| slot.borrow_mut().take());
        if let Some(callback) = callback {
            callback(event);
            CALLBACK.with(|slot| {
                let mut guard = slot.borrow_mut();
                if guard.is_none() {
                    *guard = Some(callback);
                }
            });
        }
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_COMMAND => 0,
        WM_APP_SHUTDOWN => {
            state_do(|state| state.shutdown = true);
            0
        }
        WM_HOTKEY => {
            if wparam as i32 == HOTKEY_ID {
                state_do(|state| state.on_hotkey());
            }
            0
        }
        WM_CLIPBOARDUPDATE_MSG => {
            state_do(|state| state.on_clipboard_update());
            0
        }
        WM_TRAY => {
            if wparam as u32 == TRAY_ID {
                match (lparam as u32) & 0xFFFF {
                    WM_LBUTTONDBLCLK => state_do(|state| state.events.push_back(Event::Show)),
                    WM_RBUTTONUP | WM_CONTEXTMENU => state_do(|state| {
                        state.events.push_back(Event::Exit);
                        state.shutdown = true;
                    }),
                    _ => {}
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn add_tray(hwnd: HWND) -> bool {
    let icon = unsafe { LoadIconW(ptr::null_mut(), IDI_APPLICATION) };
    if icon.is_null() {
        return false;
    }
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = icon;
    for (slot, unit) in data.szTip.iter_mut().zip("Paste3000".encode_utf16()) {
        *slot = unit;
    }
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) != 0 }
}

fn remove_tray(hwnd: HWND) {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn focus_snapshot() -> Option<(usize, usize, u32, u32)> {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_null() {
        return None;
    }
    let mut pid = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(foreground, &mut pid) };
    if thread == 0 || pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    if unsafe { GetGUIThreadInfo(thread, &mut info) } == 0 || info.hwndFocus.is_null() {
        return None;
    }
    let focus = info.hwndFocus;
    if unsafe { GetAncestor(focus, GA_ROOT) } != foreground {
        return None;
    }
    if unsafe { IsWindowVisible(foreground) == 0 || IsWindowVisible(focus) == 0 } {
        return None;
    }
    Some((foreground as usize, focus as usize, pid, thread))
}

#[derive(Clone, Copy)]
struct LiveFocus {
    foreground: usize,
    focus: usize,
    focus_root: usize,
    pid: u32,
    thread: u32,
    focus_pid: u32,
    focus_thread: u32,
    visible: bool,
    edit_class: bool,
}

fn live_focus() -> LiveFocus {
    let foreground = unsafe { GetForegroundWindow() };
    let mut pid = 0u32;
    let mut thread = 0u32;
    if !foreground.is_null() {
        thread = unsafe { GetWindowThreadProcessId(foreground, &mut pid) };
    }
    let mut focus = ptr::null_mut();
    let mut focus_root = ptr::null_mut();
    let mut focus_pid = 0u32;
    let mut focus_thread = 0u32;
    let mut visible = false;
    let mut edit_class = false;
    if thread != 0 {
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if unsafe { GetGUIThreadInfo(thread, &mut info) } != 0 && !info.hwndFocus.is_null() {
            focus = info.hwndFocus;
            focus_root = unsafe { GetAncestor(focus, GA_ROOT) };
            focus_thread = unsafe { GetWindowThreadProcessId(focus, &mut focus_pid) };
            edit_class = recognized_edit_class(&window_class(focus));
            visible = unsafe {
                IsWindow(foreground) != 0
                    && IsWindowVisible(foreground) != 0
                    && IsWindow(focus) != 0
                    && IsWindowVisible(focus) != 0
            };
        }
    }
    LiveFocus {
        foreground: foreground as usize,
        focus: focus as usize,
        focus_root: focus_root as usize,
        pid,
        thread,
        focus_pid,
        focus_thread,
        visible,
        edit_class,
    }
}

fn window_class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..(len as usize).min(buffer.len())])
}

fn open_clipboard_with_timeout(hwnd: HWND) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(CLIPBOARD_RETRY_MS);
    loop {
        if unsafe { OpenClipboard(hwnd) } != 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("timed out opening clipboard".to_string());
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn read_plain_text(hwnd: HWND, expected_seq: u32) -> Option<String> {
    open_clipboard_with_timeout(hwnd).ok()?;
    let _open = ClipboardOpenGuard;
    if unsafe { GetClipboardSequenceNumber() } != expected_seq {
        return None;
    }
    let mut formats: Vec<(u32, Option<String>)> = Vec::new();
    let mut format = 0u32;
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            break;
        }
        if formats.len() >= MAX_CLIPBOARD_FORMATS {
            return None;
        }
        let name = if format >= CF_REGISTERED_FORMAT_START {
            let mut buffer = [0u16; 128];
            let len = unsafe { GetClipboardFormatNameW(format, buffer.as_mut_ptr(), buffer.len() as i32) };
            if len <= 0 {
                return None;
            }
            let len = (len as usize).min(buffer.len());
            Some(String::from_utf16_lossy(&buffer[..len]))
        } else {
            None
        };
        formats.push((format, name));
    }
    if !formats_are_plain_text(&formats) {
        return None;
    }
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT_FORMAT) };
    if handle.is_null() {
        return None;
    }
    let byte_len = unsafe { GlobalSize(handle as HGLOBAL) };
    if byte_len < 2 || byte_len % 2 != 0 || byte_len > MAX_CLIPBOARD_GLOBAL_BYTES {
        return None;
    }
    let units_len = (byte_len / 2).min(MAX_TEXT_BYTES + 1);
    let locked = unsafe { GlobalLock(handle as HGLOBAL) };
    if locked.is_null() {
        return None;
    }
    let _lock = GlobalLockGuard {
        handle: handle as HGLOBAL,
    };
    let units = unsafe { std::slice::from_raw_parts(locked as *const u16, units_len) };
    decode_clipboard_units(units).ok()
}

struct ClipboardOpenGuard;

impl Drop for ClipboardOpenGuard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

struct GlobalMemGuard {
    handle: HGLOBAL,
    owned: bool,
}

impl GlobalMemGuard {
    fn disarm(&mut self) {
        self.owned = false;
    }
}

impl Drop for GlobalMemGuard {
    fn drop(&mut self) {
        if self.owned {
            unsafe { GlobalFree(self.handle) };
        }
    }
}

struct GlobalLockGuard {
    handle: HGLOBAL,
}

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.handle) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateDecision {
    Ignore,
    Suppressed,
    Read,
}

fn clipboard_update_decision(
    enabled: bool,
    seq: u32,
    last_seq: u32,
    owner: usize,
    owner_pid: u32,
    own_hwnd: usize,
    own_pid: u32,
    own_write: Option<u32>,
) -> UpdateDecision {
    if !enabled || seq == 0 || seq == last_seq {
        return UpdateDecision::Ignore;
    }
    if owner != 0 && owner == own_hwnd && owner_pid == own_pid && own_write == Some(seq) {
        UpdateDecision::Suppressed
    } else {
        UpdateDecision::Read
    }
}

fn validate_text(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("empty text");
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err("text exceeds 4096 UTF-8 bytes");
    }
    if text.trim().is_empty() {
        return Err("blank text");
    }
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
    {
        return Err("text contains control characters");
    }
    Ok(())
}

fn decode_clipboard_units(units: &[u16]) -> Result<String, &'static str> {
    if units.is_empty() || units.len() > MAX_TEXT_BYTES + 1 {
        return Err("clipboard text is out of bounds");
    }
    let Some(nul) = units.iter().position(|&unit| unit == 0) else {
        return Err("clipboard text is unterminated");
    };
    let text = String::from_utf16(&units[..nul]).map_err(|_| "clipboard text is invalid UTF-16")?;
    validate_text(&text)?;
    Ok(text)
}

fn is_protected_format_name(name: &str) -> bool {
    PROTECTED_FORMAT_NAMES
        .iter()
        .any(|protected| name.eq_ignore_ascii_case(protected))
}

fn classify_format(format: u32, name: Option<&str>) -> bool {
    if name.is_some_and(is_protected_format_name) {
        return false;
    }
    matches!(
        format,
        CF_TEXT_FORMAT | CF_OEMTEXT_FORMAT | CF_UNICODETEXT_FORMAT | CF_LOCALE_FORMAT
    )
}

fn formats_are_plain_text(formats: &[(u32, Option<String>)]) -> bool {
    !formats.is_empty()
        && formats.len() <= MAX_CLIPBOARD_FORMATS
        && formats
            .iter()
            .all(|(format, name)| classify_format(*format, name.as_deref()))
        && formats
            .iter()
            .any(|(format, _)| *format == CF_UNICODETEXT_FORMAT)
}

fn recognized_edit_class(class_name: &str) -> bool {
    let name = class_name.trim_end_matches('\0');
    if name.eq_ignore_ascii_case("edit") {
        return true;
    }
    match name.to_ascii_lowercase().strip_prefix("richedit") {
        Some(rest) => rest.chars().all(|ch| ch.is_ascii_alphanumeric()),
        None => false,
    }
}

fn target_matches(target: Target, live: LiveFocus, own_pid: u32) -> bool {
    target.root != 0
        && target.focus != 0
        && target.pid != 0
        && target.thread != 0
        && target.seq != 0
        && target.pid != own_pid
        && live.visible
        && live.edit_class
        && live.foreground == target.root
        && live.focus == target.focus
        && live.focus_root == target.root
        && live.pid == target.pid
        && live.thread == target.thread
        && live.focus_pid == target.pid
        && live.focus_thread == target.thread
}

fn target_ready(target: Target, current: Option<Target>, live: LiveFocus, own_pid: u32) -> bool {
    current == Some(target) && target_matches(target, live, own_pid)
}

/// True while the foreground panel window has an active IMM composition string.
/// A missing context is normal when no IME is active.
pub(super) fn ime_composing(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let himc = unsafe { ImmGetContext(hwnd) };
    if himc.is_null() {
        return false;
    }
    let bytes = unsafe { ImmGetCompositionStringW(himc, GCS_COMPSTR, ptr::null_mut(), 0) };
    unsafe { ImmReleaseContext(hwnd, himc) };
    composition_active(true, bytes)
}

fn composition_active(has_context: bool, comp_bytes: i32) -> bool {
    has_context && comp_bytes > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn plain(items: &[(u32, Option<&str>)]) -> bool {
        let owned: Vec<(u32, Option<String>)> = items
            .iter()
            .map(|(format, name)| (*format, name.map(str::to_string)))
            .collect();
        formats_are_plain_text(&owned)
    }

    #[test]
    fn text_limit_and_quality_are_enforced() {
        assert!(validate_text(&"a".repeat(MAX_TEXT_BYTES)).is_ok());
        assert!(validate_text(&"a".repeat(MAX_TEXT_BYTES + 1)).is_err());
        assert!(validate_text(&"中".repeat(1365)).is_ok());
        assert!(validate_text(&"中".repeat(1366)).is_err());
        assert!(validate_text("").is_err());
        assert!(validate_text(" \t\r\n ").is_err());
        assert!(validate_text("a\tb\nc\r").is_ok());
        assert!(validate_text("a\0b").is_err());
        assert!(validate_text("a\u{1b}b").is_err());
    }

    #[test]
    fn clipboard_utf16_is_bounded_terminated_and_valid() {
        assert_eq!(decode_clipboard_units(&units("hello 中文")).unwrap(), "hello 中文");
        assert!(decode_clipboard_units(&[0]).is_err());
        assert!(decode_clipboard_units(&units("   ")).is_err());
        let unterminated: Vec<u16> = "abc".encode_utf16().collect();
        assert!(decode_clipboard_units(&unterminated).is_err());
        assert!(decode_clipboard_units(&[0xD800, 0]).is_err());
        let mut too_long = vec![b'a' as u16; MAX_TEXT_BYTES + 1];
        too_long.push(0);
        assert!(decode_clipboard_units(&too_long).is_err());
        let mut max = vec![b'a' as u16; MAX_TEXT_BYTES];
        max.push(0);
        assert_eq!(decode_clipboard_units(&max).unwrap().len(), MAX_TEXT_BYTES);
        let no_nul = vec![b'a' as u16; MAX_TEXT_BYTES];
        assert!(decode_clipboard_units(&no_nul).is_err());
        let mut padded = units("ok");
        padded.extend_from_slice(&[0, 0x41]);
        assert_eq!(decode_clipboard_units(&padded).unwrap(), "ok");
    }

    #[test]
    fn only_plain_unprotected_clipboard_formats_are_accepted() {
        assert!(plain(&[(CF_UNICODETEXT_FORMAT, None)]));
        assert!(plain(&[
            (CF_UNICODETEXT_FORMAT, None),
            (CF_TEXT_FORMAT, None),
            (CF_OEMTEXT_FORMAT, None),
            (CF_LOCALE_FORMAT, None),
        ]));
        assert!(!plain(&[]));
        assert!(!plain(&[(CF_TEXT_FORMAT, None)]));
        assert!(!plain(&[(CF_UNICODETEXT_FORMAT, None), (8, None)]));
        assert!(!plain(&[(CF_UNICODETEXT_FORMAT, None), (15, None)]));
        assert!(!plain(&[
            (CF_UNICODETEXT_FORMAT, None),
            (0xC000, Some("HTML Format")),
        ]));
        for name in PROTECTED_FORMAT_NAMES {
            assert!(is_protected_format_name(name));
            assert!(is_protected_format_name(&name.to_ascii_lowercase()));
            assert!(!plain(&[
                (CF_UNICODETEXT_FORMAT, None),
                (0xC000, Some(name)),
                (CF_UNICODETEXT_FORMAT, Some(name)),
            ]));
        }
        assert!(!is_protected_format_name("Ole Private Data"));
    }

    #[test]
    fn only_standard_edit_controls_are_recognized() {
        for name in [
            "Edit",
            "EDIT",
            "RichEdit",
            "RichEdit20A",
            "RichEdit20W",
            "RICHEDIT50W",
            "RichEdit60W",
        ] {
            assert!(recognized_edit_class(name), "{name}");
        }
        for name in [
            "",
            "EditX",
            "Static",
            "Chrome_RenderWidgetHostHWND",
            "RichEdit Extra",
            "Rich Edit",
        ] {
            assert!(!recognized_edit_class(name), "{name}");
        }
    }

    fn base_target() -> Target {
        Target {
            root: 10,
            focus: 11,
            pid: 20,
            thread: 21,
            seq: 1,
        }
    }

    fn base_live(target: Target) -> LiveFocus {
        LiveFocus {
            foreground: target.root,
            focus: target.focus,
            focus_root: target.root,
            pid: target.pid,
            thread: target.thread,
            focus_pid: target.pid,
            focus_thread: target.thread,
            visible: true,
            edit_class: true,
        }
    }

    #[test]
    fn paste_requires_exact_current_focus_identity_and_sequence() {
        let target = base_target();
        let live = base_live(target);
        assert!(target_ready(target, Some(target), live, 99));
        assert!(!target_ready(target, None, live, 99));
        assert!(!target_ready(
            target,
            Some(Target { seq: 2, ..target }),
            live,
            99
        ));
        assert!(!target_ready(target, Some(target), live, target.pid));
        let mutations = [
            LiveFocus { foreground: 12, ..live },
            LiveFocus { focus: 12, ..live },
            LiveFocus { focus_root: 12, ..live },
            LiveFocus { pid: 22, ..live },
            LiveFocus { thread: 23, ..live },
            LiveFocus { focus_pid: 22, ..live },
            LiveFocus { focus_thread: 23, ..live },
            LiveFocus { visible: false, ..live },
            LiveFocus { edit_class: false, ..live },
        ];
        for mutated in mutations {
            assert!(!target_ready(target, Some(target), mutated, 99));
        }
        for zero in [
            Target { root: 0, ..target },
            Target { focus: 0, ..target },
            Target { pid: 0, ..target },
            Target { thread: 0, ..target },
            Target { seq: 0, ..target },
        ] {
            assert!(!target_ready(zero, Some(zero), base_live(target), 99));
        }
    }

    #[test]
    fn clipboard_updates_suppress_only_our_exact_writeback() {
        use UpdateDecision::*;
        let (own_hwnd, own_pid) = (100usize, 7u32);
        assert_eq!(
            clipboard_update_decision(false, 5, 4, 0, 0, own_hwnd, own_pid, Some(5)),
            Ignore
        );
        assert_eq!(
            clipboard_update_decision(true, 0, 4, 0, 0, own_hwnd, own_pid, None),
            Ignore
        );
        assert_eq!(
            clipboard_update_decision(true, 4, 4, 0, 0, own_hwnd, own_pid, None),
            Ignore
        );
        assert_eq!(
            clipboard_update_decision(true, 5, 4, own_hwnd, own_pid, own_hwnd, own_pid, Some(5)),
            Suppressed
        );
        assert_eq!(
            clipboard_update_decision(true, 5, 4, 0, 0, own_hwnd, own_pid, Some(5)),
            Read
        );
        assert_eq!(
            clipboard_update_decision(true, 5, 4, own_hwnd, 9, own_hwnd, own_pid, Some(5)),
            Read
        );
        assert_eq!(
            clipboard_update_decision(true, 6, 4, own_hwnd, own_pid, own_hwnd, own_pid, Some(5)),
            Read
        );
        assert_eq!(
            clipboard_update_decision(true, 5, 4, own_hwnd, own_pid, own_hwnd, own_pid, None),
            Read
        );
    }

    #[test]
    fn timed_out_requests_are_cancelled_and_never_run_later() {
        let queue = Mutex::new(VecDeque::new());
        let (reply_a, response_a) = mpsc::sync_channel(1);
        let cancelled_a = Arc::new(AtomicBool::new(false));
        let (reply_b, response_b) = mpsc::sync_channel(1);
        let cancelled_b = Arc::new(AtomicBool::new(false));
        queue.lock().unwrap().push_back(QueuedCommand {
            id: 1,
            cancelled: Arc::clone(&cancelled_a),
            command: Command::Copy("first".to_string()),
            reply: reply_a,
        });
        queue.lock().unwrap().push_back(QueuedCommand {
            id: 2,
            cancelled: Arc::clone(&cancelled_b),
            command: Command::Copy("second".to_string()),
            reply: reply_b,
        });
        cancel_queued(&queue, 1, &cancelled_a);
        assert!(cancelled_a.load(Ordering::Acquire));
        assert!(matches!(
            response_a.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        let ready = pop_ready(&queue).expect("second command remains");
        assert_eq!(ready.id, 2);
        assert!(pop_ready(&queue).is_none());
        let cancelled_c = Arc::new(AtomicBool::new(true));
        let (reply_c, response_c) = mpsc::sync_channel(1);
        queue.lock().unwrap().push_back(QueuedCommand {
            id: 3,
            cancelled: cancelled_c,
            command: Command::Capture(true),
            reply: reply_c,
        });
        assert!(pop_ready(&queue).is_none());
        assert!(matches!(
            response_c.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        drop(ready);
        assert!(matches!(
            response_b.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn production_never_injects_input_hooks_or_logs_content() {
        let source = include_str!("platform.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "SendInput",
            "keybd_event",
            "SetWindowsHookEx",
            "println!",
            "eprintln!",
            "dbg!",
        ] {
            assert!(
                !production.contains(forbidden),
                "forbidden token in production: {forbidden}"
            );
        }
    }

    #[test]
    fn pending_capture_events_are_discarded_on_pause_and_resume() {
        let mut events = VecDeque::from([
            Event::Text("stale".to_string()),
            Event::Show,
            Event::Text("also stale".to_string()),
            Event::Wake(base_target()),
        ]);
        discard_pending_captures(&mut events);
        assert!(matches!(events.pop_front(), Some(Event::Show)));
        assert!(matches!(events.pop_front(), Some(Event::Wake(_))));
        assert!(events.is_empty());
        let mut only_text = VecDeque::from([Event::Text("stale".to_string())]);
        discard_pending_captures(&mut only_text);
        assert!(only_text.is_empty());
    }

    #[test]
    fn ime_composition_requires_positive_composition_bytes() {
        assert!(composition_active(true, 2));
        assert!(composition_active(true, 10));
        assert!(!composition_active(true, 0));
        assert!(!composition_active(true, -1));
        assert!(!composition_active(false, 8));
    }

    #[test]
    fn cleanup_releases_listener_hotkey_tray_and_window() {
        let source = include_str!("platform.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        let cleanup = production
            .split("fn cleanup_state(state: &ThreadState)")
            .nth(1)
            .and_then(|rest| rest.split("fn cancel_queued").next())
            .unwrap();
        for token in [
            "RemoveClipboardFormatListener",
            "UnregisterHotKey",
            "remove_tray",
            "DestroyWindow",
        ] {
            assert!(cleanup.contains(token), "cleanup missing {token}");
        }
    }
}
