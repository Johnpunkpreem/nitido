//! Encuentra la ventana del reproductor y la zona exacta del video.

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR};

const MIN_W: i32 = 160;
const MIN_H: i32 = 90;

/// Cámaras de seguridad: usa VLC por dentro y tiene además una ventana de ajustes.
pub const ASOMATE: &str = "asomate.exe";

#[derive(Clone, PartialEq)]
pub struct Player {
    /// Ventana principal, la que se captura.
    pub window: HWND,
    /// Ventana que contiene solo la imagen; puede ser la principal.
    pub video: HWND,
    pub exe: String,
}

pub fn size(r: &RECT) -> (i32, i32) {
    (r.right - r.left, r.bottom - r.top)
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Contenido de una aplicación de la Tienda cuya ventana exterior pertenece a Windows.
fn store_content(h: HWND) -> Option<HWND> {
    if class_name(h) != "ApplicationFrameWindow" {
        return None;
    }
    child_windows(h).into_iter().find(|&c| class_name(c) == "Windows.UI.Core.CoreWindow")
}

/// Programa al que pertenece la ventana, en minúsculas.
pub fn exe_name(h: HWND) -> Option<String> {
    process_exe(store_content(h).unwrap_or(h))
}

fn process_exe(h: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(path.rsplit('\\').next()?.to_lowercase())
    }
}

unsafe extern "system" fn collect(h: HWND, out: LPARAM) -> BOOL {
    let list = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
    list.push(h);
    true.into()
}

fn top_windows() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) };
    list
}

fn child_windows(parent: HWND) -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumChildWindows(Some(parent), Some(collect), LPARAM(&raw mut list as isize)) };
    list
}

fn window_rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.ok()?;
    Some(r)
}

fn big_enough(r: &RECT) -> bool {
    let (w, h) = size(r);
    w >= MIN_W && h >= MIN_H
}

/// Visible, sin minimizar y no oculta por Windows (otro escritorio, app suspendida).
pub fn is_shown(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        cloaked == 0
    }
}

/// Ventana del video dentro de `window`. `None` si el reproductor no está mostrando video.
fn video_window(window: HWND, exe: &str) -> Option<HWND> {
    if let Some(content) = store_content(window) {
        return Some(content);
    }
    // Estos programas dibujan el video en una ventana hija propia.
    let prefix = match exe {
        "vlc.exe" => "VLC video output",
        ASOMATE => "VLC video",
        "stremio-shell-ng.exe" => "mpv",
        // La vista de video es la primera ventana hija, sea cual sea el renderizador elegido.
        "mpc-hc.exe" | "mpc-hc64.exe" | "mpc-be.exe" | "mpc-be64.exe" => "Afx:",
        "wmplayer.exe" => "EVRVideoHandler",
        _ => return Some(window),
    };
    let child = child_windows(window).into_iter().find(|&c| {
        unsafe { IsWindowVisible(c) }.as_bool()
            && class_name(c).starts_with(prefix)
            && window_rect(c).is_some_and(|r| big_enough(&r))
    });
    match child {
        // Puede mostrar varias cámaras: se toma el panel que las contiene a todas.
        Some(c) if exe == ASOMATE => top_child(window, c),
        Some(c) => Some(c),
        // Sin video solo muestran sus menús o ajustes: no hay nada que mejorar.
        None if matches!(exe, "vlc.exe" | "stremio-shell-ng.exe" | ASOMATE) => None,
        None => Some(window),
    }
}

/// Hija directa de `window` que contiene a `child`.
fn top_child(window: HWND, mut child: HWND) -> Option<HWND> {
    loop {
        let parent = unsafe { GetAncestor(child, GA_PARENT) };
        if parent == window {
            return Some(child);
        }
        if parent.is_invalid() {
            return None;
        }
        child = parent;
    }
}

/// Programas con alguna ventana, aunque esté oculta.
pub fn running() -> impl Iterator<Item = String> {
    top_windows().into_iter().filter_map(process_exe)
}

fn inspect(window: HWND, players: &[String], current: Option<&Player>) -> Option<Player> {
    if !is_shown(window) || !window_rect(window).is_some_and(|r| big_enough(&r)) {
        return None;
    }
    // A pantalla completa, las aplicaciones de la Tienda separan su contenido de la ventana
    // y ya no se sabe de quién es: se recuerda.
    let known = current.filter(|c| c.window == window).map(|c| c.exe.clone());
    let exe = match known {
        Some(exe) => exe,
        None => exe_name(window)?,
    };
    if !players.contains(&exe) {
        return None;
    }
    // Diálogos y menús no cuentan, pero Windows Media Player usa una ventana así a pantalla
    // completa, y Asómate siempre, para no salir en la barra de tareas.
    if unsafe { GetWindow(window, GW_OWNER) }.is_ok_and(|o| !o.is_invalid())
        && exe != ASOMATE
        && class_name(window) != "WMPTransition"
    {
        return None;
    }
    let video = video_window(window, &exe)?;
    Some(Player { window, video, exe })
}

/// Prefiere la ventana en primer plano, luego la que ya se usaba y luego la más alta en el orden.
pub fn find(players: &[String], current: Option<&Player>) -> Option<Player> {
    let front = unsafe { GetForegroundWindow() };
    if let Some(p) = inspect(front, players, current) {
        return Some(p);
    }
    if let Some(p) = current.and_then(|c| inspect(c.window, players, current)) {
        return Some(p);
    }
    top_windows().into_iter().find_map(|h| inspect(h, players, current))
}

/// Zona del video en coordenadas de pantalla.
pub fn video_rect(p: &Player) -> Option<RECT> {
    // A pantalla completa algunos encogen la zona del video al mostrar su barra de tiempo.
    // Se usa siempre la pantalla entera para que la imagen no se mueva.
    if let Some(full) = fullscreen_rect(p.window) {
        return Some(full);
    }
    let r = if p.video == p.window {
        let mut c = RECT::default();
        let mut o = POINT::default();
        unsafe {
            GetClientRect(p.window, &mut c).ok()?;
            ClientToScreen(p.window, &mut o).ok().ok()?;
        }
        RECT { left: o.x, top: o.y, right: o.x + c.right, bottom: o.y + c.bottom }
    } else {
        window_rect(p.video)?
    };
    // Una ventana maximizada sobresale un poco: solo cuenta la parte capturable.
    let f = frame_bounds(p.window)?;
    let r = RECT {
        left: r.left.max(f.left),
        top: r.top.max(f.top),
        right: r.right.min(f.right),
        bottom: r.bottom.min(f.bottom),
    };
    big_enough(&r).then_some(r)
}

/// Límites de la ventana si ocupa el monitor entero y no tiene barra de título.
fn fullscreen_rect(h: HWND) -> Option<RECT> {
    let frame = frame_bounds(h)?;
    let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
    if style & WS_CAPTION.0 == WS_CAPTION.0 {
        return None;
    }
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some(())?;
    (info.rcMonitor == frame).then_some(frame)
}

/// Límites visibles de la ventana: coinciden con el fotograma que entrega la captura.
pub fn frame_bounds(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(r)
}
