//! Clipboard + Ctrl+V emulation for auto-pasting transcriptions into the active input.

/// Copy text to clipboard and emulate Ctrl+V so it lands in the focused input.
pub fn paste_text(text: &str) -> Result<(), String> {
    paste_text_at(text, 0)
}

/// Вставка с восстановлением фокуса на окно, которое было активно при старте записи.
/// Важно для микрофона: пока шла запись, фокус мог уйти на оверлей или другое окно.
pub fn paste_text_at(text: &str, hwnd: isize) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard: {e}"))?;
    cb.set_text(text).map_err(|e| format!("set text: {e}"))?;
    if hwnd != 0 {
        restore_foreground(hwnd);
    }
    // small delay so the clipboard owner change settles before the paste keystroke
    std::thread::sleep(std::time::Duration::from_millis(60));
    emulate_ctrl_v()
}

/// SetForegroundWindow из фонового процесса обычно игнорируется Windows —
/// помогает AttachThreadInput к потоку текущего foreground-окна.
#[cfg(windows)]
fn restore_foreground(hwnd: isize) {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
    };
    unsafe {
        let target = hwnd as _;
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return;
        }
        let cur_tid = GetCurrentThreadId();
        let fg_tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        if fg_tid != 0 && fg_tid != cur_tid {
            AttachThreadInput(cur_tid, fg_tid, 1);
            SetForegroundWindow(target);
            AttachThreadInput(cur_tid, fg_tid, 0);
        } else {
            SetForegroundWindow(target);
        }
    }
    // даём оконному менеджеру время переключить фокус
    std::thread::sleep(std::time::Duration::from_millis(80));
}

#[cfg(not(windows))]
fn restore_foreground(_hwnd: isize) {}

pub fn copy_only(text: &str) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard: {e}"))?;
    cb.set_text(text).map_err(|e| format!("set text: {e}"))?;
    Ok(())
}

fn emulate_ctrl_v() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| format!("enigo: {e}"))?;
    enigo.key(Key::Control, Direction::Press).map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(30));
    enigo.key(Key::V, Direction::Click).map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(30));
    enigo.key(Key::Control, Direction::Release).map_err(|e| e.to_string())?;
    Ok(())
}
