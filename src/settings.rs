//! Ajustes guardados en disco y estado compartido entre el motor y el panel.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::messages::{Lang, Notice};
use crate::players;
use crate::quality::Cuts;

/// Hasta 1 es el rango normal; por encima, el nivel Extremo.
pub const MAX_INTENSITY: f32 = 1.5;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub intensity: f32,
    pub upscale: bool,
    pub denoise: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { intensity: 0.55, upscale: true, denoise: 0.0 }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// Quitar efectos si la gráfica no llega a tiempo.
    pub auto_quality: bool,
    pub language: Lang,
    /// Ejecutables que se mejoran, en minúsculas y con `.exe`.
    pub players: Vec<String>,
    /// Reproductores de la lista que están desactivados.
    pub paused: BTreeSet<String>,
    /// Reproductores detectados que ya se añadieron: si se quitan, no vuelven solos.
    pub seen: BTreeSet<String>,
    /// Ajustes por reproductor. Los que no están usan `Look::default()`.
    pub profiles: BTreeMap<String, Look>,
}

impl Default for Settings {
    fn default() -> Self {
        let players = [
            "vlc.exe",
            "mpc-hc64.exe",
            "mpc-hc.exe",
            "mpc-be64.exe",
            "mpv.exe",
            "mpvnet.exe",
            "potplayermini64.exe",
            "smplayer.exe",
            "kmplayer64.exe",
            "wmplayer.exe",
            "microsoft.media.player.exe",
            "stremio-shell-ng.exe",
        ];
        Self {
            enabled: true,
            auto_quality: true,
            language: Lang::system(),
            players: players.map(String::from).to_vec(),
            paused: BTreeSet::new(),
            seen: BTreeSet::new(),
            profiles: BTreeMap::new(),
        }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Nitido").join("ajustes.json"))
    }

    pub fn load() -> Self {
        let mut s: Self = Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        s.add_new();
        s
    }

    /// Lo que admiten las versiones nuevas se añade una vez a las listas que ya existían.
    fn add_new(&mut self) {
        self.add_detected(&BTreeSet::from([players::ASOMATE.to_string()]), false);
    }

    /// Añade los reproductores encontrados. Los que ya se añadieron antes solo vuelven con `all`.
    pub fn add_detected(&mut self, found: &BTreeSet<String>, all: bool) {
        for exe in found {
            let new = self.seen.insert(exe.clone());
            if (new || all) && !self.players.contains(exe) {
                self.players.push(exe.clone());
            }
        }
    }

    pub fn active_players(&self) -> Vec<String> {
        self.players.iter().filter(|p| !self.paused.contains(*p)).cloned().collect()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::path() else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)
    }

    pub fn look(&self, player: &str) -> Look {
        self.profiles.get(player).copied().unwrap_or_default()
    }
}

/// Lo que el motor cuenta al panel.
#[derive(Clone, Default)]
pub struct Status {
    pub player: Option<String>,
    pub source: (u32, u32),
    pub output: (u32, u32),
    pub fps: f32,
    pub gpu: String,
    /// Parte del tiempo disponible que usa la gráfica; 1 es el límite.
    pub load: Option<f32>,
    pub cuts: Cuts,
    pub error: Option<Notice>,
}

#[derive(Default)]
pub struct State {
    pub settings: Settings,
    pub status: Status,
    pub fullscreen: bool,
    pub compare: bool,
    /// Reproductores encontrados en el equipo; `None` mientras se buscan.
    pub installed: Option<BTreeSet<String>>,
    /// Atajos que ya usa otro programa.
    pub taken_keys: Vec<&'static str>,
    /// Se pidió el panel; solo cuenta si aún no se ha creado.
    pub open_panel: bool,
    pub quit: bool,
}

pub struct Shared {
    state: Mutex<State>,
    pub ctx: OnceLock<egui::Context>,
}

impl Shared {
    pub fn new(settings: Settings) -> Self {
        Self {
            state: Mutex::new(State { settings, ..Default::default() }),
            ctx: OnceLock::new(),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn repaint(&self) {
        if let Some(ctx) = self.ctx.get() {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_ajustes_de_versiones_anteriores() {
        let old = r#"{"enabled":false,"profiles":{"vlc.exe":{"intensity":0.9,"upscale":true,"denoise":0.0}}}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(!s.enabled);
        assert_eq!(s.look("vlc.exe").intensity, 0.9);
        assert_eq!(s.language, Lang::system());
    }

    #[test]
    fn lo_detectado_se_anade_una_sola_vez() {
        let mut s: Settings = serde_json::from_str(r#"{"players":["vlc.exe"]}"#).unwrap();
        let found = BTreeSet::from(["vlc.exe".to_string(), "kodi.exe".to_string()]);
        s.add_detected(&found, false);
        assert_eq!(s.players, ["vlc.exe", "kodi.exe"]);
        // Si la persona lo quita, no vuelve al reabrir, pero sí al pedirlo con el botón.
        s.players.pop();
        let mut s: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        s.add_detected(&found, false);
        assert_eq!(s.players, ["vlc.exe"]);
        s.add_detected(&found, true);
        assert_eq!(s.players, ["vlc.exe", "kodi.exe"]);
    }

    #[test]
    fn asomate_se_anade_una_vez_a_listas_anteriores() {
        let mut s: Settings = serde_json::from_str(r#"{"players":["vlc.exe"]}"#).unwrap();
        s.add_new();
        assert_eq!(s.players, ["vlc.exe", "asomate.exe"]);
        s.players.pop();
        s.add_new();
        assert_eq!(s.players, ["vlc.exe"]);
    }

    #[test]
    fn desactivar_conserva_el_reproductor_en_la_lista() {
        let mut s = Settings::default();
        s.paused.insert("vlc.exe".into());
        assert!(s.players.iter().any(|p| p == "vlc.exe"));
        assert!(!s.active_players().iter().any(|p| p == "vlc.exe"));
        assert_eq!(s.active_players().len(), s.players.len() - 1);
    }

    #[test]
    fn guarda_el_idioma() {
        let s = Settings { language: Lang::En, ..Default::default() };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.language, Lang::En);
    }
}
