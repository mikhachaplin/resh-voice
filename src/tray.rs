//! Системный трей на чистом win32: скрытое окно + Shell_NotifyIcon + popup-меню.
//! Своя реализация вместо tray-item: полный контроль над quirks win32
//! (SetForegroundWindow перед TrackPopupMenu — иначе клики по меню не регистрируются).

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::mpsc::{channel, Receiver, SendError, Sender};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAYICON: u32 = WM_APP + 1;
const ID_OPEN: u32 = 1001;
const ID_COPY: u32 = 1002;
const ID_QUIT: u32 = 1003;

pub enum TrayCmd {
    Open,
    Copy,
    Quit,
}

#[derive(Clone, Copy)]
pub struct Window(isize);

impl Window {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let RawWindowHandle::Win32(handle) = cc.window_handle().unwrap().as_raw() else {
            unreachable!()
        };
        Self(handle.hwnd.get())
    }

    pub fn channel<T>(self) -> (UiSender<T>, Receiver<T>) {
        let (tx, rx) = channel();
        (UiSender(tx, self), rx)
    }
}

pub fn shutdown(hwnd: isize) {
    unsafe {
        SendMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
    }
}

pub struct UiSender<T>(Sender<T>, Window);

impl<T> UiSender<T> {
    pub fn send(&self, event: T) -> Result<(), SendError<T>> {
        self.0.send(event)?;
        // Hidden windows don't get winit's normal invalidation-driven WM_PAINT.
        unsafe {
            PostMessageW(self.1 .0 as HWND, WM_PAINT, 0, 0);
        }
        Ok(())
    }
}

struct TrayState {
    tx: UiSender<TrayCmd>,
}

static mut STATE_PTR: usize = 0;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let mouse = (lparam as u32) & 0xFFFF;
            if mouse == WM_RBUTTONUP || mouse == WM_CONTEXTMENU {
                show_menu(hwnd);
            } else if mouse == WM_LBUTTONDBLCLK {
                // двойной клик левой — тоже открывает окно
                let state = STATE_PTR as *const TrayState;
                if !state.is_null() {
                    crate::log_line(crate::i18n::t("tray: двойной клик"));
                    let _ = (*state).tx.send(TrayCmd::Open);
                }
            }
            0
        }
        WM_DESTROY => {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let state = STATE_PTR as *const TrayState;
    if state.is_null() {
        return;
    }
    let menu = CreatePopupMenu();
    if menu.is_null() {
        crate::log_line("tray: CreatePopupMenu failed");
        return;
    }
    let open_w: Vec<u16> = crate::i18n::t("Открыть").encode_utf16().chain(std::iter::once(0)).collect();
    let copy_w: Vec<u16> = crate::i18n::t("Копировать последнюю").encode_utf16().chain(std::iter::once(0)).collect();
    let quit_w: Vec<u16> = crate::i18n::t("Выход").encode_utf16().chain(std::iter::once(0)).collect();
    AppendMenuW(menu, MF_STRING, ID_OPEN as usize, open_w.as_ptr());
    AppendMenuW(menu, MF_STRING, ID_COPY as usize, copy_w.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(menu, MF_STRING, ID_QUIT as usize, quit_w.as_ptr());

    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    // без SetForegroundWindow меню не отслеживает клики корректно (известный quirk win32)
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    match cmd as u32 {
        ID_OPEN => {
            crate::log_line(crate::i18n::t("tray: команда Открыть"));
            let _ = (*state).tx.send(TrayCmd::Open);
        }
        ID_COPY => {
            crate::log_line(crate::i18n::t("tray: команда Копировать"));
            let _ = (*state).tx.send(TrayCmd::Copy);
        }
        ID_QUIT => {
            crate::log_line(crate::i18n::t("tray: команда Выход"));
            let _ = (*state).tx.send(TrayCmd::Quit);
        }
        _ => {}
    }
}

pub fn load_icon() -> usize {
    let ico = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("icon.ico")))
        .unwrap_or_else(|| std::path::PathBuf::from("icon.ico"));
    let wide: Vec<u16> = ico
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        LoadImageW(
            std::ptr::null_mut(),
            wide.as_ptr(),
            IMAGE_ICON,
            0,
            0,
            LR_LOADFROMFILE | LR_DEFAULTSIZE,
        ) as usize
    }
}

pub fn spawn_tray(tx: UiSender<TrayCmd>) -> Option<isize> {
    let (ready, init) = channel();
    std::thread::spawn(move || unsafe {
        let hicon = load_icon();
        if hicon == 0 {
            crate::log_line(crate::i18n::t("tray: иконка не загружена"));
            return;
        }
        let state = Box::new(TrayState { tx });
        STATE_PTR = &*state as *const TrayState as usize;

        let class_name: Vec<u16> = "DictaphoneTrayWnd\0".encode_utf16().collect();
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.style = CS_DBLCLKS;
        wc.lpszClassName = class_name.as_ptr();
        wc.hInstance = GetModuleHandleW(std::ptr::null());
        if RegisterClassW(&wc) == 0 {
            crate::log_line("tray: RegisterClassW failed");
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            wc.hInstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            crate::log_line("tray: CreateWindowExW failed");
            return;
        }

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = hicon as *mut core::ffi::c_void;
        let tip: Vec<u16> = crate::i18n::t("Resh Voice — голосовой ввод")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let n = tip.len().min(nid.szTip.len());
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            crate::log_line("tray: Shell_NotifyIconW failed");
            return;
        }
        crate::log_line(crate::i18n::t("tray: иконка в трее"));
        let _ = ready.send(hwnd as isize);

        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        STATE_PTR = 0;
        DestroyIcon(nid.hIcon);
    });
    init.recv().ok()
}
