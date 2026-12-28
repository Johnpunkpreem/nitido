//! Idioma y avisos. Cada aviso guarda ambos textos, así cambia al instante con el idioma.

use std::error::Error;
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    /// Idioma de Windows, para la primera vez que se abre el programa.
    pub fn system() -> Self {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            safe fn GetUserDefaultUILanguage() -> u16;
        }
        Self::from_windows(GetUserDefaultUILanguage())
    }

    /// Español en cualquiera de sus variantes; inglés para todos los demás idiomas.
    fn from_windows(id: u16) -> Self {
        const PRIMARY: u16 = 0x3ff;
        const SPANISH: u16 = 0x0a;
        if id & PRIMARY == SPANISH { Self::Es } else { Self::En }
    }

    pub fn tr<'a>(self, es: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Es => es,
            Self::En => en,
        }
    }
}

/// Error propio, en español y en inglés.
#[derive(Debug)]
pub struct Msg(pub &'static str, pub &'static str);

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.1)
    }
}

impl Error for Msg {}

pub const NO_DX12: Msg =
    Msg("la gráfica no está usando Direct3D 12", "the graphics card is not using Direct3D 12");
pub const NO_D3D11: Msg =
    Msg("no se pudo iniciar Direct3D 11", "Direct3D 11 could not be started");
pub const NO_SHARING: Msg = Msg(
    "la gráfica no pudo compartir la imagen del video",
    "the graphics card could not share the video image",
);
pub const NO_WINDOW: Msg =
    Msg("no se pudo preparar la ventana de imagen", "the image window could not be prepared");
pub const NO_SURFACE: Msg = Msg(
    "la gráfica no es compatible con la ventana de imagen",
    "the graphics card does not support the image window",
);
pub const NO_OUTPUT: Msg =
    Msg("no se pudo mostrar la imagen mejorada", "the enhanced image could not be shown");
pub const NO_MONITOR: Msg = Msg("no se encontró el monitor", "the monitor could not be found");

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    es: String,
    en: String,
}

impl Notice {
    pub fn new(es: &str, en: &str, cause: &(dyn Error + 'static)) -> Self {
        // Windows describe sus errores en el idioma del sistema: el código sirve en ambos.
        let (a, b) = if let Some(m) = cause.downcast_ref::<Msg>() {
            (m.0.to_string(), m.1.to_string())
        } else if let Some(e) = cause.downcast_ref::<windows::core::Error>() {
            let code = format!("{:#010X}", e.code().0);
            (format!("error de Windows {code}"), format!("Windows error {code}"))
        } else if let Some(code) =
            cause.downcast_ref::<std::io::Error>().and_then(|e| e.raw_os_error())
        {
            (format!("error de Windows {code}"), format!("Windows error {code}"))
        } else {
            (format!("detalle técnico: {cause}"), format!("technical detail: {cause}"))
        };
        Self { es: format!("{es}: {a}."), en: format!("{en}: {b}.") }
    }

    pub fn text(&self, lang: Lang) -> &str {
        lang.tr(&self.es, &self.en)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detecta_el_idioma_de_windows() {
        for spanish in [0x0c0a, 0x080a, 0x2c0a, 0x540a, 0x280a] {
            assert_eq!(Lang::from_windows(spanish), Lang::Es, "{spanish:#x}");
        }
        // inglés EE. UU., inglés R. U., francés, portugués, catalán, japonés
        for other in [0x0409, 0x0809, 0x040c, 0x0416, 0x0403, 0x0411] {
            assert_eq!(Lang::from_windows(other), Lang::En, "{other:#x}");
        }
    }

    #[test]
    fn los_avisos_tienen_ambos_idiomas() {
        let n = Notice::new("Falló", "Failed", &NO_MONITOR);
        assert_eq!(n.text(Lang::Es), "Falló: no se encontró el monitor.");
        assert_eq!(n.text(Lang::En), "Failed: the monitor could not be found.");
    }

    #[test]
    fn los_errores_de_windows_usan_su_codigo() {
        let e = windows::core::Error::from_hresult(windows::core::HRESULT(0x887A0005u32 as i32));
        let n = Notice::new("Falló", "Failed", &e);
        assert_eq!(n.text(Lang::Es), "Falló: error de Windows 0x887A0005.");
        assert_eq!(n.text(Lang::En), "Failed: Windows error 0x887A0005.");
        let n = Notice::new("Falló", "Failed", &std::io::Error::from_raw_os_error(5));
        assert_eq!(n.text(Lang::En), "Failed: Windows error 5.");
    }
}
