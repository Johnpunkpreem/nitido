//! Busca qué reproductores conocidos están instalados. Solo lee el registro y mira carpetas.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows_registry::{CLASSES_ROOT, CURRENT_USER, Key, LOCAL_MACHINE};

use crate::players;
use crate::settings::Shared;

/// Ejecutable y nombre para mostrar.
pub const CATALOG: &[(&str, &str)] = &[
    ("vlc.exe", "VLC"),
    ("mpc-hc64.exe", "MPC-HC"),
    ("mpc-hc.exe", "MPC-HC (32-bit)"),
    ("mpc-be64.exe", "MPC-BE"),
    ("mpc-be.exe", "MPC-BE (32-bit)"),
    ("mpv.exe", "mpv"),
    ("mpvnet.exe", "mpv.net"),
    ("potplayermini64.exe", "PotPlayer"),
    ("potplayermini.exe", "PotPlayer (32-bit)"),
    ("smplayer.exe", "SMPlayer"),
    ("kmplayer64.exe", "KMPlayer"),
    ("kmplayer.exe", "KMPlayer (32-bit)"),
    ("wmplayer.exe", "Windows Media Player"),
    (MEDIA_PLAYER, "Media Player"),
    (MOVIES_TV, "Movies & TV"),
    ("stremio-shell-ng.exe", "Stremio"),
    ("stremio.exe", "Stremio 4"),
    ("kodi.exe", "Kodi"),
    ("plex.exe", "Plex"),
    ("jellyfinmediaplayer.exe", "Jellyfin Media Player"),
    ("gom.exe", "GOM Player"),
    ("gom64.exe", "GOM Player+"),
    ("bsplayer.exe", "BS.Player"),
    (players::ASOMATE, "Asómate"),
];

const MEDIA_PLAYER: &str = "microsoft.media.player.exe";
const MOVIES_TV: &str = "video.ui.exe";
const STORE_APPS: &[(&str, &str)] =
    &[("Microsoft.ZuneMusic_", MEDIA_PLAYER), ("Microsoft.ZuneVideo_", MOVIES_TV)];

pub fn display_name(exe: &str) -> Option<&'static str> {
    CATALOG.iter().find(|(e, _)| *e == exe).map(|(_, n)| *n)
}

/// Busca en segundo plano. Con `add_all` también recupera los que se quitaron de la lista.
pub fn start(shared: &Arc<Shared>, add_all: bool) {
    let shared = shared.clone();
    std::thread::spawn(move || {
        let found = installed();
        let mut s = shared.lock();
        s.settings.add_detected(&found, add_all);
        s.installed = Some(found);
        drop(s);
        shared.repaint();
    });
}

fn installed() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut folders = BTreeSet::new();

    for root in [CURRENT_USER, LOCAL_MACHINE] {
        for software in ["Software", "Software\\WOW6432Node"] {
            let base = format!("{software}\\Microsoft\\Windows\\CurrentVersion");
            for (exe, _) in CATALOG {
                if let Ok(key) = root.open(format!("{base}\\App Paths\\{exe}"))
                    && key.get_string("").is_ok_and(|p| command_path(&p).is_file())
                {
                    found.insert(exe.to_string());
                }
            }
            if let Ok(list) = root.open(format!("{base}\\Uninstall")) {
                install_folders(&list, &mut folders);
            }
        }
    }
    // Programas usados alguna vez con "Abrir con": cubre versiones portátiles.
    for (exe, _) in CATALOG {
        if let Ok(key) = CLASSES_ROOT.open(format!("Applications\\{exe}\\shell\\open\\command"))
            && key.get_string("").is_ok_and(|p| command_path(&p).is_file())
        {
            found.insert(exe.to_string());
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(dir) = std::env::var_os(var) {
            folders.insert(PathBuf::from(dir).join("Windows Media Player"));
        }
    }
    for folder in &folders {
        search_folder(folder, &mut found);
    }
    // Los que están abiertos ahora, aunque no tengan instalador.
    found.extend(players::running().filter(|exe| display_name(exe).is_some()));

    let packages = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages";
    if let Ok(names) = CURRENT_USER.open(packages).and_then(|k| Ok(k.keys()?.collect::<Vec<_>>())) {
        for (prefix, exe) in STORE_APPS {
            if names.iter().any(|n| n.starts_with(prefix)) {
                found.insert(exe.to_string());
            }
        }
    }
    found
}

fn install_folders(list: &Key, folders: &mut BTreeSet<PathBuf>) {
    let Ok(names) = list.keys() else { return };
    for app in names.filter_map(|n| list.open(n).ok()) {
        if let Ok(dir) = app.get_string("InstallLocation") {
            folders.insert(PathBuf::from(dir.trim().trim_matches('"')));
        }
        if let Ok(icon) = app.get_string("DisplayIcon")
            && let Some(dir) = command_path(&icon).parent()
        {
            folders.insert(dir.to_path_buf());
        }
    }
}

/// Mira la carpeta y sus subcarpetas directas (K-Lite, por ejemplo, guarda MPC-HC en una).
fn search_folder(folder: &Path, found: &mut BTreeSet<String>) {
    // Ni rutas relativas ni la raíz de un disco.
    if !folder.is_absolute() || folder.parent().is_none() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut check = |name: std::ffi::OsString| {
        let name = name.to_string_lossy().to_lowercase();
        if display_name(&name).is_some() {
            found.insert(name);
        }
    };
    let mut inner = Vec::new();
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            inner.push(entry.path());
        } else {
            check(entry.file_name());
        }
    }
    for dir in inner.into_iter().take(40) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            check(entry.file_name());
        }
    }
}

/// Ruta del programa dentro de textos como `"C:\X\a.exe" "%1"` o `C:\X\a.exe,0`.
fn command_path(text: &str) -> PathBuf {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('"') {
        return PathBuf::from(rest.split('"').next().unwrap_or_default());
    }
    match text.to_ascii_lowercase().find(".exe") {
        Some(i) => PathBuf::from(&text[..i + 4]),
        None => PathBuf::from(text.split(',').next().unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrae_la_ruta_del_programa() {
        let path = PathBuf::from(r"C:\Mis cosas\vlc.exe");
        for text in [
            r#""C:\Mis cosas\vlc.exe" "%1""#,
            r"C:\Mis cosas\vlc.exe,0",
            r"C:\Mis cosas\vlc.exe %1",
            r"C:\Mis cosas\vlc.exe",
        ] {
            assert_eq!(command_path(text), path, "{text}");
        }
    }

    #[test]
    fn busca_tambien_en_subcarpetas() {
        let base = std::env::temp_dir().join(format!("nitido-prueba-{}", std::process::id()));
        let sub = base.join("MPC-HC64");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(base.join("VLC.exe"), "").unwrap();
        std::fs::write(sub.join("mpc-hc64.exe"), "").unwrap();
        std::fs::write(base.join("otro.exe"), "").unwrap();
        let mut found = BTreeSet::new();
        search_folder(&base, &mut found);
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["mpc-hc64.exe", "vlc.exe"]);
    }
}
