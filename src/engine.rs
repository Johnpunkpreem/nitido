//! Hilo del motor: sigue al reproductor, captura, dibuja encima y atiende atajos y bandeja.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::ViewportCommand;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::capture::Capture;
use crate::messages::{Lang, NO_MONITOR, NO_WINDOW, Notice};
use crate::players::{self, Player};
use crate::quality::{self, Cuts, Governor};
use crate::render::{Renderer, Result};
use crate::settings::{Look, MAX_INTENSITY, Shared, Status};

const TICK: Duration = Duration::from_millis(50);
/// Segundos que se recuerda la fluidez del video.
const FPS_MEMORY: usize = 20;
const CURSOR_IDLE: Duration = Duration::from_secs(2);

const HK_TOGGLE: i32 = 1;
const HK_FULL: i32 = 2;
const HK_COMPARE: i32 = 3;
const HK_LESS: i32 = 4;
const HK_MORE: i32 = 5;
const HK_ESC: i32 = 6;

thread_local! {
    static EXIT_FULL: Cell<bool> = const { Cell::new(false) };
    static LAST_MOUSE: Cell<(isize, Option<Instant>)> = const { Cell::new((0, None)) };
}

unsafe extern "system" fn overlay_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDBLCLK => {
            EXIT_FULL.set(true);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            // Windows repite este mensaje aunque el ratón no se mueva.
            if LAST_MOUSE.get().0 != l.0 {
                LAST_MOUSE.set((l.0, Some(Instant::now())));
                let _ = unsafe { SetCursor(LoadCursorW(None, IDC_ARROW).ok()) };
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let active = LAST_MOUSE.get().1.is_some_and(|t| t.elapsed() < CURSOR_IDLE);
            unsafe { SetCursor(if active { LoadCursorW(None, IDC_ARROW).ok() } else { None }) };
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(h, msg, w, l) },
    }
}

fn create_overlay() -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            lpszClassName: w!("NitidoSuperpuesta"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let h = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("NitidoSuperpuesta"),
            w!("Nítido (imagen)"),
            WS_POPUP,
            0,
            0,
            16,
            16,
            None,
            None,
            Some(instance),
            None,
        )?;
        SetLayeredWindowAttributes(h, Default::default(), 255, LWA_ALPHA)?;
        Ok(h)
    }
}

/// Gráfica conectada al monitor donde está la ventana; evita copiar entre dos gráficas.
fn adapter_for(monitor: HMONITOR) -> Option<(i32, u32)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for i in 0.. {
            let adapter = factory.EnumAdapters1(i).ok()?;
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else { break };
                if output.GetDesc().is_ok_and(|d| d.Monitor == monitor) {
                    let luid = adapter.GetDesc1().ok()?.AdapterLuid;
                    return Some((luid.HighPart, luid.LowPart));
                }
            }
        }
        None
    }
}

fn monitor_rect(monitor: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some(info.rcMonitor)
}

/// `a` está por encima de `b`, aunque haya otras ventanas en medio.
fn is_above(a: HWND, b: HWND) -> bool {
    let mut h = b;
    while let Ok(next) = unsafe { GetWindow(h, GW_HWNDPREV) } {
        if next == a {
            return true;
        }
        h = next;
    }
    false
}

fn is_topmost(h: HWND) -> bool {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

/// Icono: un triángulo de reproducción sobre fondo violeta.
pub fn icon_rgba(n: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            let r = 0.22;
            let (dx, dy) = ((u - 0.5).abs() - (0.5 - r), (v - 0.5).abs() - (0.5 - r));
            let inside = dx.max(0.0).hypot(dy.max(0.0)) <= r;
            let play = u > 0.34 && (v - 0.5).abs() < (0.76 - u) * 0.62;
            px.extend_from_slice(match (inside, play) {
                (false, _) => &[0, 0, 0, 0],
                (true, true) => &[255, 255, 255, 255],
                (true, false) => &[108, 78, 230, 255],
            });
        }
    }
    px
}

struct Tray {
    icon: TrayIcon,
    open: MenuItem,
    toggle: MenuItem,
    quit: MenuItem,
}

impl Tray {
    fn update(&self, lang: Lang, player: Option<&str>) {
        self.open.set_text(lang.tr("Abrir panel", "Open panel"));
        self.toggle.set_text(lang.tr("Activar o desactivar", "Turn on or off"));
        self.quit.set_text(lang.tr("Salir", "Quit"));
        let tip = player.map_or("Nítido".into(), |p| {
            format!("Nítido: {} {p}", lang.tr("mejorando", "enhancing"))
        });
        let _ = self.icon.set_tooltip(Some(tip));
    }

    fn new() -> Result<Self> {
        let open = MenuItem::new("", true, None);
        let toggle = MenuItem::new("", true, None);
        let quit = MenuItem::new("", true, None);
        let menu = Menu::with_items(&[&open, &toggle, &quit])?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("Nítido")
            .with_icon(Icon::from_rgba(icon_rgba(32), 32, 32)?)
            .build()?;
        Ok(Self { icon, open, toggle, quit })
    }
}

/// Todo lo que existe mientras hay un reproductor activo.
struct Session {
    player: Player,
    capture: Capture,
    frames: u32,
    since: Instant,
    governor: Governor,
    /// Efectos elegidos la última vez: si cambian, se vuelve a medir desde cero.
    chosen: (bool, bool),
    enlarging: bool,
    /// Fluidez de los últimos segundos; la mayor indica cuánto tiempo hay por fotograma.
    recent_fps: VecDeque<f32>,
}

struct Engine {
    shared: Arc<Shared>,
    overlay: HWND,
    frame_event: HANDLE,
    renderer: Option<Renderer>,
    session: Option<Session>,
    fullscreen: bool,
    drawn: Option<(Look, bool)>,
    visible: bool,
    retry_at: Instant,
    /// NITIDO_CARGA=4 finge una gráfica cuatro veces más lenta, para probar la calidad automática.
    slowdown: f32,
}

pub fn run(shared: Arc<Shared>) {
    if let Err(e) = run_inner(&shared) {
        shared.lock().status.error =
            Some(Notice::new("El motor se detuvo", "The engine stopped", e.as_ref()));
        // Sin motor no hay icono junto al reloj: el aviso solo se ve en el panel.
        open_panel(&shared);
    }
}

fn run_inner(shared: &Arc<Shared>) -> Result<()> {
    let overlay = create_overlay()?;
    let frame_event = unsafe { CreateEventW(None, false, false, None)? };
    // Al iniciar sesión, la barra de tareas puede tardar en estar lista.
    let mut attempts = 60;
    let tray = loop {
        match Tray::new() {
            Ok(tray) => break tray,
            Err(e) if attempts == 0 => return Err(e),
            Err(_) if shared.lock().quit => return Ok(()),
            Err(_) => attempts -= 1,
        }
        std::thread::sleep(Duration::from_millis(500));
    };

    let mut taken = Vec::new();
    for (id, key, name) in [
        (HK_TOGGLE, VK_F9, "Ctrl+F9"),
        (HK_FULL, VK_F10, "Ctrl+F10"),
        (HK_COMPARE, VK_F11, "Ctrl+F11"),
        (HK_LESS, VK_F7, "Ctrl+F7"),
        (HK_MORE, VK_F8, "Ctrl+F8"),
    ] {
        if unsafe { RegisterHotKey(None, id, MOD_CONTROL, key.0 as u32) }.is_err() {
            taken.push(name);
        }
    }
    shared.lock().taken_keys = taken;

    let mut engine = Engine {
        shared: shared.clone(),
        overlay,
        frame_event,
        renderer: None,
        session: None,
        fullscreen: false,
        drawn: None,
        visible: false,
        retry_at: Instant::now(),
        slowdown: std::env::var("NITIDO_CARGA").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0),
    };

    let mut tray_shown = None;
    let mut next_tick = Instant::now();
    loop {
        let wait = next_tick.saturating_duration_since(Instant::now()).as_millis() as u32;
        unsafe {
            MsgWaitForMultipleObjectsEx(Some(&[frame_event]), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_HOTKEY {
                    engine.hotkey(msg.wParam.0 as i32);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if EXIT_FULL.take() {
            shared.lock().fullscreen = false;
            shared.repaint();
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == tray.open.id() {
                open_panel(shared);
            } else if event.id == tray.toggle.id() {
                engine.hotkey(HK_TOGGLE);
            } else if event.id == tray.quit.id() {
                shared.lock().quit = true;
                shared.repaint();
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left, button_state: MouseButtonState::Up, ..
            } = event
            {
                open_panel(shared);
            }
        }
        if shared.lock().quit {
            engine.stop();
            return Ok(());
        }

        let ticked = Instant::now() >= next_tick;
        if ticked {
            next_tick = Instant::now() + TICK;
        }
        if let Err(e) = engine.step(ticked) {
            // Suele pasar si se cierra el reproductor o se reinicia el controlador gráfico.
            engine.stop();
            engine.renderer = None;
            engine.retry_at = Instant::now() + Duration::from_secs(1);
            shared.lock().status.error = Some(Notice::new(
                "No se pudo mejorar el video, se intentará de nuevo",
                "The video could not be enhanced, trying again",
                e.as_ref(),
            ));
            shared.repaint();
        }
        if ticked {
            let s = shared.lock();
            let now = (s.settings.language, s.status.player.clone());
            drop(s);
            if tray_shown.as_ref() != Some(&now) {
                tray.update(now.0, now.1.as_deref());
                tray_shown = Some(now);
            }
        }
    }
}

fn open_panel(shared: &Shared) {
    shared.lock().open_panel = true;
    if let Some(ctx) = shared.ctx.get() {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

impl Engine {
    fn hotkey(&mut self, id: i32) {
        let mut s = self.shared.lock();
        match id {
            HK_TOGGLE => s.settings.enabled = !s.settings.enabled,
            HK_FULL => s.fullscreen = self.session.is_some() && !s.fullscreen,
            HK_COMPARE => s.compare = !s.compare,
            HK_ESC => s.fullscreen = false,
            HK_LESS | HK_MORE => {
                if let Some(exe) = self.session.as_ref().map(|x| x.player.exe.clone()) {
                    let mut look = s.settings.look(&exe);
                    let step = if id == HK_MORE { 0.1 } else { -0.1 };
                    look.intensity = (look.intensity + step).clamp(0.0, MAX_INTENSITY);
                    s.settings.profiles.insert(exe, look);
                }
            }
            _ => {}
        }
        drop(s);
        self.shared.repaint();
    }

    fn step(&mut self, ticked: bool) -> Result<()> {
        if ticked {
            self.track()?;
        }
        let Some(session) = &mut self.session else { return Ok(()) };
        let (chosen, compare, auto) = {
            let s = self.shared.lock();
            (s.settings.look(&session.player.exe), s.compare, s.settings.auto_quality)
        };
        let effects = (chosen.denoise > 0.0, chosen.upscale);
        if !auto || effects != session.chosen {
            session.governor = Governor::default();
            session.chosen = effects;
        }
        let cuts = Cuts::new(session.governor.level, chosen, session.enlarging);
        let look = cuts.apply(chosen);
        let (Some(video), Some(frame)) =
            (players::video_rect(&session.player), players::frame_bounds(session.player.window))
        else {
            return self.hide();
        };
        let region = RECT {
            left: video.left - frame.left,
            top: video.top - frame.top,
            right: video.right - frame.left,
            bottom: video.bottom - frame.top,
        };
        let renderer = self.renderer.as_mut().ok_or(NO_WINDOW)?;
        let fresh = session.capture.update(&renderer.gpu, region, self.fullscreen)?;
        if fresh {
            session.frames += 1;
        }

        let monitor =
            unsafe { MonitorFromWindow(session.player.window, MONITOR_DEFAULTTONEAREST) };
        let target = if self.fullscreen {
            monitor_rect(monitor).ok_or(NO_MONITOR)?
        } else {
            video
        };
        let Some((view, size)) = session.capture.image() else { return Ok(()) };

        let (w, h) = players::size(&target);
        let mut current = RECT::default();
        let _ = unsafe { GetWindowRect(self.overlay, &mut current) };
        let moved = current != target;
        if moved {
            unsafe {
                SetWindowPos(
                    self.overlay, None, target.left, target.top, w, h,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
            }
        }
        let output = if fresh || moved || !self.visible || self.drawn != Some((look, compare)) {
            renderer.resize((w as u32, h as u32));
            let out = renderer.draw(view, size, look, compare)?;
            self.drawn = Some((look, compare));
            Some(out)
        } else {
            None
        };
        if ticked || !self.visible {
            self.stack()?;
        }

        let session = self.session.as_mut().unwrap();
        let elapsed = session.since.elapsed();
        let mut s = self.shared.lock();
        let mut changed = false;
        if let Some(out) = output {
            changed |= s.status.source != size || s.status.output != out;
            s.status.source = size;
            s.status.output = out;
            session.enlarging = out.0 > size.0;
        }
        if elapsed >= Duration::from_secs(1) {
            let fps = session.frames as f32 / elapsed.as_secs_f32();
            s.status.fps = fps;
            session.recent_fps.push_back(fps);
            if session.recent_fps.len() > FPS_MEMORY {
                session.recent_fps.pop_front();
            }
            let target = session.recent_fps.iter().copied().fold(24.0, f32::max);
            let time = self.renderer.as_mut().and_then(Renderer::take_gpu_time);
            // En pausa no hay fotogramas nuevos: no dice nada sobre la carga.
            if let Some(ms) = time.filter(|_| session.frames >= 5) {
                let load = ms * target / 1000.0 * self.slowdown;
                s.status.load = Some(load);
                if auto {
                    session.governor.tick(load, quality::removable(chosen, session.enlarging));
                }
            }
            session.frames = 0;
            session.since = Instant::now();
            changed = true;
        }
        changed |= s.status.cuts != cuts;
        s.status.cuts = cuts;
        drop(s);
        if changed {
            self.shared.repaint();
        }
        Ok(())
    }

    /// Elige el reproductor y abre o cierra la captura según haga falta.
    fn track(&mut self) -> Result<()> {
        let (enabled, list, mut want_full) = {
            let s = self.shared.lock();
            (s.settings.enabled, s.settings.active_players(), s.fullscreen)
        };
        let player = if enabled {
            players::find(&list, self.session.as_ref().map(|s| &s.player))
        } else {
            None
        };
        let Some(player) = player else {
            self.stop();
            return Ok(());
        };

        if self.session.as_ref().is_none_or(|s| s.player.window != player.window) {
            if Instant::now() < self.retry_at {
                return Ok(());
            }
            self.stop();
            if self.renderer.is_none() {
                let monitor =
                    unsafe { MonitorFromWindow(player.window, MONITOR_DEFAULTTONEAREST) };
                self.renderer =
                    Some(Renderer::new(self.overlay.0 as isize, adapter_for(monitor))?);
            }
            let gpu = &self.renderer.as_ref().unwrap().gpu;
            let capture = Capture::new(gpu, player.window, self.frame_event)?;
            let mut s = self.shared.lock();
            s.status = Status {
                player: Some(player.exe.clone()),
                gpu: gpu.name.clone(),
                ..Default::default()
            };
            drop(s);
            self.shared.repaint();
            self.session = Some(Session {
                player,
                capture,
                frames: 0,
                since: Instant::now(),
                governor: Governor::default(),
                chosen: Default::default(),
                enlarging: false,
                recent_fps: VecDeque::new(),
            });
        } else if let Some(s) = &mut self.session {
            s.player = player;
        }

        // Al cambiar a otra aplicación se sale de pantalla completa, para no taparla.
        let front = unsafe { GetForegroundWindow() };
        if want_full && self.fullscreen && !front.is_invalid() {
            let front_exe = players::exe_name(front);
            let ours = self.session.as_ref().map(|s| s.player.exe.clone());
            let same = self.session.as_ref().is_some_and(|s| s.player.window == front);
            if !same
                && front_exe != ours && front_exe.as_deref() != Some("nitido.exe") {
                want_full = false;
                self.shared.lock().fullscreen = false;
                self.shared.repaint();
            }
        }
        if want_full != self.fullscreen {
            self.set_fullscreen(want_full);
        }
        Ok(())
    }

    fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
        unsafe {
            // En pantalla completa los clics no deben llegar al reproductor: caerían en otro sitio.
            let style = GetWindowLongPtrW(self.overlay, GWL_EXSTYLE);
            let flag = WS_EX_TRANSPARENT.0 as isize;
            SetWindowLongPtrW(self.overlay, GWL_EXSTYLE, if on { style & !flag } else { style | flag });
            if on {
                let _ = RegisterHotKey(None, HK_ESC, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32);
                if let Some(s) = &self.session {
                    // Para que el teclado (espacio, flechas) siga controlando el reproductor.
                    let _ = SetForegroundWindow(s.player.window);
                }
            } else {
                let _ = UnregisterHotKey(None, HK_ESC);
            }
        }
    }

    /// Coloca la imagen justo encima del reproductor, sin tapar otras ventanas.
    fn stack(&mut self) -> Result<()> {
        let Some(session) = &self.session else { return Ok(()) };
        let player = session.player.window;
        let above = unsafe { GetWindow(player, GW_HWNDPREV) }.unwrap_or_default();
        let after = if self.fullscreen {
            // Un reproductor que siempre está al frente puede haber quedado encima.
            if is_topmost(self.overlay) && self.visible && is_above(self.overlay, player) {
                return Ok(());
            }
            HWND_TOPMOST
        } else if above == self.overlay && self.visible {
            return Ok(());
        } else if is_topmost(player) {
            // Justo encima de él, no de todo: puede haber otras ventanas al frente.
            if above.is_invalid() || above == self.overlay { HWND_TOPMOST } else { above }
        } else if above.is_invalid() || above == self.overlay || is_topmost(above) {
            HWND_NOTOPMOST
        } else {
            above
        };
        unsafe {
            if !self.fullscreen && !is_topmost(player) && is_topmost(self.overlay) {
                SetWindowPos(
                    self.overlay, Some(HWND_NOTOPMOST), 0, 0, 0, 0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                )?;
            }
            SetWindowPos(
                self.overlay, Some(after), 0, 0, 0, 0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )?;
        }
        self.visible = true;
        Ok(())
    }

    fn hide(&mut self) -> Result<()> {
        if self.visible {
            let _ = unsafe { ShowWindow(self.overlay, SW_HIDE) };
            self.visible = false;
        }
        Ok(())
    }

    fn stop(&mut self) {
        let _ = self.hide();
        if self.fullscreen {
            self.set_fullscreen(false);
        }
        self.drawn = None;
        if self.session.take().is_some() {
            let mut s = self.shared.lock();
            s.fullscreen = false;
            s.status = Status::default();
            drop(s);
            self.shared.repaint();
        }
    }
}
