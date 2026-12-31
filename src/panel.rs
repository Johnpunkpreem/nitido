//! Panel de control.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Slider, ViewportCommand};

use crate::detect;
use crate::messages::{Lang, Notice};
use crate::settings::{MAX_INTENSITY, Settings, Shared};
use crate::startup;

const ACCENT: Color32 = Color32::from_rgb(150, 125, 255);
const PRESETS: [(&str, &str, f32); 4] = [
    ("Suave", "Soft", 0.3),
    ("Media", "Medium", 0.55),
    ("Fuerte", "Strong", 0.9),
    ("Extremo", "Extreme", MAX_INTENSITY),
];
const ON: Color32 = Color32::from_rgb(92, 66, 205);
const WARNING: Color32 = Color32::from_rgb(255, 150, 120);
const DEFAULT_PLAYER: &str = "vlc.exe";

pub struct Panel {
    shared: Arc<Shared>,
    saved: Settings,
    dirty_since: Option<Instant>,
    new_player: String,
    /// Último reproductor visto: sus ajustes siguen a mano aunque se cierre.
    editing: String,
    save_error: Option<Notice>,
    startup: bool,
    startup_checked: Instant,
    startup_error: Option<Notice>,
}

/// Espera sin ventana a que se pida el panel, guardando mientras tanto lo que cambie con los
/// atajos. Devuelve `false` si se eligió salir.
pub fn wait_until_wanted(shared: &Shared, saved: &mut Settings) -> bool {
    let mut last = saved.clone();
    loop {
        std::thread::sleep(Duration::from_millis(150));
        let (settings, open, quit) = {
            let s = shared.lock();
            (s.settings.clone(), s.open_panel, s.quit)
        };
        // Con dos lecturas iguales, el cambio ya terminó.
        if settings != *saved && (settings == last || quit) && settings.save().is_ok() {
            *saved = settings.clone();
        }
        if quit || open {
            return !quit;
        }
        last = settings;
    }
}

impl Panel {
    pub fn new(cc: &eframe::CreationContext<'_>, shared: Arc<Shared>, saved: Settings) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let _ = shared.ctx.set(cc.egui_ctx.clone());
        Self {
            shared,
            saved,
            dirty_since: None,
            new_player: String::new(),
            editing: DEFAULT_PLAYER.into(),
            save_error: None,
            startup: startup::enabled(),
            startup_checked: Instant::now(),
            startup_error: None,
        }
    }

    fn save(&mut self, settings: Settings) {
        self.save_error = settings.save().err().map(|e| {
            Notice::new("No se pudieron guardar los ajustes", "Settings could not be saved", &e)
        });
        self.saved = settings;
        self.dirty_since = None;
    }
}

impl eframe::App for Panel {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let (settings, quit) = {
            let s = self.shared.lock();
            (s.settings.clone(), s.quit)
        };
        // Se guarda cuando el control lleva un momento quieto.
        if settings == self.saved {
            self.dirty_since = None;
        } else if quit
            || self.dirty_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(500)
        {
            self.save(settings);
        } else {
            ctx.request_repaint_after(Duration::from_millis(550));
        }

        if quit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if ctx.input(|i| i.viewport().close_requested()) {
            // Cerrar el panel lo oculta: el programa sigue junto al reloj.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::Frame::central_panel(ui.style()).inner_margin(18.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.contents(ui));
        });
    }
}

impl Panel {
    fn contents(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.spacing_mut().slider_width = 230.0;
        let shared = self.shared.clone();
        let mut s = shared.lock();
        let status = s.status.clone();
        let lang = s.settings.language;
        let tr = |es: &'static str, en: &'static str| lang.tr(es, en);
        if let Some(p) = &status.player {
            self.editing = p.clone();
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new("Nítido").size(26.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let on = s.settings.enabled;
                let text = if on { tr("Activado", "On") } else { tr("Desactivado", "Off") };
                let mut button = egui::Button::new(RichText::new(text).strong());
                if on {
                    button = button.fill(ON);
                }
                if ui.add(button).clicked() {
                    s.settings.enabled = !on;
                }
                key(ui, "Ctrl+F9");
            });
        });

        // Alto fijo: si no, los botones saltarían bajo el ratón al activar o desactivar.
        ui.vertical(|ui| {
            ui.set_min_height(62.0);
            match &status.player {
            Some(p) if status.source.0 > 0 => {
                ui.colored_label(ACCENT, format!("{} {p}", tr("Mejorando", "Enhancing")));
                let ((a, b), (c, d)) = (status.source, status.output);
                ui.label(format!("{a}×{b} {} {c}×{d}, {:.0} fps", tr("a", "to"), status.fps));
                ui.weak(match status.load {
                    Some(l) => format!("{}, {} {:.0} %", status.gpu, tr("carga", "load"), l * 100.0),
                    None => status.gpu.clone(),
                });
            }
            Some(p) => {
                ui.colored_label(ACCENT, format!("{} {p}…", tr("Conectando con", "Connecting to")));
            }
            None if s.settings.enabled => {
                ui.label(tr(
                    "Abre un video en tu reproductor y se mejorará solo.",
                    "Open a video in your player and it will be enhanced automatically.",
                ));
            }
            None => {
                ui.weak(tr("La mejora está apagada.", "Enhancement is off."));
            }
            }
        });
        for e in status.error.iter().chain(&self.save_error).chain(&self.startup_error) {
            ui.colored_label(WARNING, e.text(lang));
        }
        if !s.taken_keys.is_empty() {
            let text = tr(
                "Otro programa ya usa estos atajos",
                "Another program already uses these shortcuts",
            );
            ui.colored_label(WARNING, format!("{text}: {}", s.taken_keys.join(", ")));
        }
        ui.separator();

        let before = s.settings.look(&self.editing);
        let mut look = before;
        ui.label(RichText::new(format!("{} {}", tr("Ajustes para", "Settings for"), self.editing)).strong());
        ui.horizontal(|ui| {
            for (es, en, value) in PRESETS {
                let selected = (look.intensity - value).abs() < 0.005;
                if ui.selectable_label(selected, tr(es, en)).clicked() {
                    look.intensity = value;
                }
            }
        });
        percent(ui, tr("Intensidad", "Intensity"), &mut look.intensity, MAX_INTENSITY);
        ui.horizontal(|ui| {
            key(ui, "Ctrl+F7");
            ui.label(tr("menos", "less"));
            ui.add_space(10.0);
            key(ui, "Ctrl+F8");
            ui.label(tr("más", "more"));
        });
        ui.add_space(4.0);
        percent(ui, tr("Quitar ruido", "Reduce noise"), &mut look.denoise, 1.0);
        ui.checkbox(&mut look.upscale, tr("Escalado mejorado (FSR)", "Enhanced upscaling (FSR)"))
            .on_hover_text(tr(
                "Se nota en pantalla completa de Nítido, cuando el video se amplía.",
                "Visible in Nítido full screen, when the video is enlarged.",
            ));
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.settings.auto_quality, tr("Calidad automática", "Automatic quality"))
                .on_hover_text(tr(
                    "Si tu gráfica no llega a tiempo, quita efectos para que el video no se trabe y los recupera cuando puede. Desactívala para usar siempre todo lo que elijas.",
                    "If your graphics card cannot keep up, effects are removed so the video stays smooth, and restored when possible. Turn it off to always use everything you choose.",
                ));
            if status.cuts != Default::default()
                && ui
                    .small_button(tr("Usar todo igualmente", "Use everything anyway"))
                    .clicked()
            {
                s.settings.auto_quality = false;
            }
        });
        // Siempre ocupa una línea, para que el panel no se mueva.
        let paused = match (status.cuts.denoise, status.cuts.upscale) {
            (true, true) => tr("quitar ruido y escalado mejorado", "noise reduction and enhanced upscaling"),
            (true, false) => tr("quitar ruido", "noise reduction"),
            (false, true) => tr("escalado mejorado", "enhanced upscaling"),
            (false, false) => "",
        };
        ui.colored_label(WARNING, if paused.is_empty() {
            String::new()
        } else {
            format!("{}: {paused}", tr("En pausa para mantener la fluidez", "Paused to stay smooth"))
        });
        if look != before {
            s.settings.profiles.insert(self.editing.clone(), look);
        }
        ui.separator();

        ui.add_enabled_ui(status.player.is_some(), |ui| {
            let text = if s.fullscreen {
                tr("Salir de pantalla completa", "Exit full screen")
            } else {
                tr("Ampliar a pantalla completa", "Enlarge to full screen")
            };
            with_key(ui, "Ctrl+F10", |ui| {
                if ui.button(text).clicked() {
                    s.fullscreen = !s.fullscreen;
                }
            });
            ui.horizontal(|ui| {
                ui.weak(tr("Para salir:", "To exit:"));
                key(ui, "Esc");
                ui.weak(tr("o doble clic", "or double-click"));
            });
            with_key(ui, "Ctrl+F11", |ui| {
                ui.checkbox(&mut s.compare, tr("Comparar original y mejorado", "Compare original and enhanced"));
            });
        });
        ui.separator();
        ui.collapsing(tr("Reproductores", "Players"), |ui| {
            let mut remove = None;
            ui.horizontal(|ui| {
                let button = egui::Button::new(tr("Detectar mis reproductores", "Detect my players"));
                if ui.add_enabled(s.installed.is_some(), button).clicked() {
                    s.installed = None;
                    detect::start(&shared, true);
                }
                match &s.installed {
                    Some(found) => ui.weak(format!("{}: {}", tr("Instalados", "Installed"), found.len())),
                    None => ui.weak(tr("Buscando…", "Searching…")),
                };
            });
            let state = &mut *s;
            let installed = state.installed.as_ref();
            let missing = |p: &str| installed.is_some_and(|l| !l.contains(p));
            let settings = &mut state.settings;
            // Primero los que están en el equipo.
            let mut order: Vec<usize> = (0..settings.players.len()).collect();
            order.sort_by_key(|&i| missing(&settings.players[i]));
            for i in order {
                let p = &settings.players[i];
                ui.horizontal(|ui| {
                    if ui.small_button(tr("Quitar", "Remove")).clicked() {
                        remove = Some(i);
                    }
                    let on = !settings.paused.contains(p);
                    let mut name = RichText::new(detect::display_name(p).unwrap_or(p));
                    if !on || missing(p) {
                        name = name.weak();
                    }
                    ui.label(name).on_hover_text(p);
                    // Uno añadido a mano puede existir aunque la búsqueda no lo conozca.
                    if missing(p) && detect::display_name(p).is_some() {
                        ui.label(RichText::new(tr("no encontrado", "not found")).small().weak());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let text = if on { tr("Activado", "On") } else { tr("Desactivado", "Off") };
                        let mut button = egui::Button::new(text).min_size(egui::vec2(92.0, 0.0));
                        if on {
                            button = button.fill(ON);
                        }
                        if ui.add(button).clicked() {
                            if on {
                                settings.paused.insert(p.clone());
                            } else {
                                settings.paused.remove(p);
                            }
                        }
                    });
                });
            }
            if let Some(i) = remove {
                let name = settings.players.remove(i);
                settings.paused.remove(&name);
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_player)
                        .hint_text(tr("programa.exe", "program.exe"))
                        .desired_width(180.0),
                );
                if ui.button(tr("Añadir", "Add")).clicked() {
                    let mut name = self.new_player.trim().to_lowercase();
                    if !name.is_empty() {
                        if !name.ends_with(".exe") {
                            name.push_str(".exe");
                        }
                        if !s.settings.players.contains(&name) {
                            s.settings.players.push(name);
                        }
                        self.new_player.clear();
                    }
                }
            });
        });

        // También se puede cambiar desde el Administrador de tareas.
        if self.startup_checked.elapsed() > Duration::from_secs(2) {
            self.startup = startup::enabled();
            self.startup_checked = Instant::now();
        }
        let mut wanted = self.startup;
        if ui
            .checkbox(&mut wanted, tr("Iniciar con Windows", "Start with Windows"))
            .on_hover_text(tr(
                "Nítido queda listo junto al reloj al encender el equipo, sin abrir esta ventana.",
                "Nítido is ready next to the clock when you turn on the computer, without opening this window.",
            ))
            .changed()
        {
            self.startup_error = startup::set(wanted).err().map(|e| {
                Notice::new(
                    "No se pudo cambiar el inicio con Windows",
                    "Starting with Windows could not be changed",
                    &e,
                )
            });
            self.startup = startup::enabled();
        }
        ui.horizontal(|ui| {
            ui.label(tr("Idioma:", "Language:"));
            ui.selectable_value(&mut s.settings.language, Lang::Es, "Español");
            ui.selectable_value(&mut s.settings.language, Lang::En, "English");
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(tr("Salir de Nítido", "Quit Nítido")).clicked() {
                s.quit = true;
                ui.ctx().request_repaint();
            }
            ui.weak(tr(
                "Al cerrar esta ventana, sigue junto al reloj.",
                "Closing this window keeps it next to the clock.",
            ));
        });
    }
}

fn percent(ui: &mut egui::Ui, label: &str, value: &mut f32, max: f32) {
    let mut p = *value * 100.0;
    if ui.add(Slider::new(&mut p, 0.0..=max * 100.0).fixed_decimals(0).suffix(" %").text(label)).changed() {
        *value = p / 100.0;
    }
}

/// Dibuja un atajo con aspecto de tecla.
fn key(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(Color32::from_rgb(52, 48, 70))
        .stroke(egui::Stroke::new(1.0, Color32::from_rgb(96, 86, 140)))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).monospace().color(Color32::WHITE)).selectable(false));
        });
}

/// Un control a la izquierda y su atajo alineado a la derecha.
fn with_key(ui: &mut egui::Ui, shortcut: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        control(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| key(ui, shortcut));
    });
}
