//! Глобальный хоткей диктовки через win32 RegisterHotKey в отдельном потоке.
//! Поток нужен потому что WM_HOTKEY приходит в очередь сообщений потока — её кто-то должен качать.

use std::sync::mpsc::Sender;

/// Парсит строку вида "Ctrl+Shift+D" в (modifiers, vk) для RegisterHotKey.
/// Поддерживаются Ctrl/Shift/Alt/Win + буквы, цифры, F1-F12, Space.
pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    let mut mods = 0u32;
    let mut vk: Option<u32> = None;
    for part in s.split('+').map(|p| p.trim()) {
        let lower = part.to_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "alt" => mods |= MOD_ALT,
            "win" | "super" => mods |= MOD_WIN,
            "" => {}
            key => {
                vk = Some(if key.len() == 1 {
                    let c = key.chars().next()?.to_ascii_uppercase();
                    match c {
                        'A'..='Z' | '0'..='9' => c as u32,
                        _ => return None,
                    }
                } else if key == "space" {
                    VK_SPACE as u32
                } else if let Some(num) = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
                    if (1..=12).contains(&num) {
                        VK_F1 as u32 + num - 1
                    } else {
                        return None;
                    }
                } else {
                    return None;
                });
            }
        }
    }
    // без модификатора хоткей съедал бы обычную печать — требуем хотя бы один
    if mods == 0 || vk.is_none() {
        return None;
    }
    Some((mods, vk?))
}

/// Запускает поток с регистрацией хоткея. При нажатии шлёт () в канал.
/// Возвращает Sender команды остановки (drop/stop через отправку true в stop канал).
pub fn spawn_hotkey_listener(
    mods: u32,
    vk: u32,
    tx: Sender<()>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY, WM_QUIT, PostThreadMessageW};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;

    std::thread::spawn(move || unsafe {
        let thread_id = GetCurrentThreadId();
        // регистрируем: hwnd=0 (сообщения в очередь потока), id=1
        if RegisterHotKey(std::ptr::null_mut(), 1, mods, vk) == 0 {
            crate::log_line("hotkey: RegisterHotKey failed (занято другой программой?)");
            return;
        }
        crate::log_line("hotkey: слушаю");
        // сигнализируем остановку через атомик: отдельный сторожевой поток шлёт WM_QUIT
        let stop2 = stop.clone();
        std::thread::spawn(move || {
            while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) };
        });
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r <= 0 {
                break; // WM_QUIT или ошибка
            }
            if msg.message == WM_HOTKEY {
                let _ = tx.send(());
            }
        }
        UnregisterHotKey(std::ptr::null_mut(), 1);
        crate::log_line("hotkey: остановлен");
    });
}
