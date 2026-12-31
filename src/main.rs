#![windows_subsystem = "windows"]

mod bars;
mod capture;
mod detect;
mod engine;
mod messages;
mod panel;
mod players;
mod quality;
mod render;
mod settings;
mod startup;

use std::sync::Arc;

use eframe::egui;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MessageBoxW};
use windows::core::w;

fn main() -> eframe::Result {
    let background = std::env::args().any(|a| a == startup::BACKGROUND);
    let settings = settings::Settings::load();
    unsafe {
        // Antes de crear ventanas: las coordenadas deben ser píxeles reales en cada monitor.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex = CreateMutexW(None, false, w!("Local\\NitidoUnaSolaVez"));
        if mutex.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            if background {
                return Ok(());
            }
            MessageBoxW(
                None,
                match settings.language {
                    messages::Lang::Es => w!("Nítido ya está abierto. Búscalo junto al reloj."),
                    messages::Lang::En => w!("Nítido is already open. Look for it next to the clock."),
                },
                w!("Nítido"),
                MB_ICONINFORMATION,
            );
            return Ok(());
        }
    }

    startup::repair();

    let mut saved = settings.clone();
    let shared = Arc::new(settings::Shared::new(settings));
    let icon = egui::IconData { rgba: engine::icon_rgba(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Nítido")
            .with_inner_size([460.0, 652.0])
            .with_min_inner_size([420.0, 360.0])
            .with_icon(icon),
        ..Default::default()
    };
    let for_engine = shared.clone();
    let worker = std::thread::spawn(move || engine::run(for_engine));
    detect::start(&shared, false);
    // Iniciado por Windows: la ventana no se crea hasta que alguien la pide junto al reloj.
    let result = if background && !panel::wait_until_wanted(&shared, &mut saved) {
        Ok(())
    } else {
        let for_panel = shared.clone();
        eframe::run_native(
            "Nítido",
            options,
            Box::new(move |cc| Ok(Box::new(panel::Panel::new(cc, for_panel, saved)))),
        )
    };
    shared.lock().quit = true;
    let _ = worker.join();
    result
}
