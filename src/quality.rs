//! Calidad automática: quita efectos si la gráfica no llega a tiempo y los recupera si sobra margen.
//!
//! La carga es el tiempo que tarda un fotograma dividido entre el tiempo disponible (1 = al límite).

use crate::settings::Look;

/// Por encima de esta carga hay riesgo de tirones.
const HIGH: f32 = 0.75;
/// Por debajo de esta carga se puede intentar recuperar un efecto.
const LOW: f32 = 0.40;
/// Segundos seguidos de carga alta antes de quitar un efecto.
const PATIENCE: u32 = 2;
/// Segundos seguidos de carga baja antes de recuperarlo; se duplica si el intento sale mal.
const FIRST_WAIT: u32 = 10;
const LONGEST_WAIT: u32 = 320;
/// Si hay que volver a quitarlo antes de estos segundos, el intento salió mal.
const TRIAL: u32 = 15;

/// Efectos que se quitaron para mantener la fluidez.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Cuts {
    pub denoise: bool,
    pub upscale: bool,
}

impl Cuts {
    /// Quita `level` efectos de los que están en uso, empezando por el más pesado.
    pub fn new(level: usize, look: Look, enlarging: bool) -> Self {
        let mut left = level.min(removable(look, enlarging));
        let mut cuts = Self::default();
        if look.denoise > 0.0 && left > 0 {
            cuts.denoise = true;
            left -= 1;
        }
        cuts.upscale = look.upscale && enlarging && left > 0;
        cuts
    }

    pub fn apply(self, mut look: Look) -> Look {
        if self.denoise {
            look.denoise = 0.0;
        }
        if self.upscale {
            look.upscale = false;
        }
        look
    }
}

/// Cuántos efectos en uso se pueden quitar. La nitidez se mantiene siempre.
pub fn removable(look: Look, enlarging: bool) -> usize {
    (look.denoise > 0.0) as usize + (look.upscale && enlarging) as usize
}

pub struct Governor {
    pub level: usize,
    high: u32,
    low: u32,
    wait: u32,
    /// Segundos desde que se recuperó un efecto, mientras dura la prueba.
    trial: Option<u32>,
}

impl Default for Governor {
    fn default() -> Self {
        Self { level: 0, high: 0, low: 0, wait: FIRST_WAIT, trial: None }
    }
}

impl Governor {
    /// Se llama una vez por segundo con la carga media de ese segundo.
    pub fn tick(&mut self, load: f32, max: usize) {
        self.level = self.level.min(max);
        self.trial = self.trial.map(|t| t + 1).filter(|&t| t <= TRIAL);

        self.high = if load > HIGH { self.high + 1 } else { 0 };
        self.low = if load < LOW { self.low + 1 } else { 0 };

        if self.high >= PATIENCE && self.level < max {
            self.level += 1;
            self.high = 0;
            if self.trial.take().is_some() {
                self.wait = (self.wait * 2).min(LONGEST_WAIT);
            }
        } else if self.low >= self.wait && self.level > 0 {
            self.level -= 1;
            self.low = 0;
            self.trial = Some(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Look = Look { intensity: 1.0, upscale: true, denoise: 0.5 };

    #[test]
    fn quita_primero_lo_mas_pesado() {
        assert_eq!(Cuts::new(0, ALL, true), Cuts { denoise: false, upscale: false });
        assert_eq!(Cuts::new(1, ALL, true), Cuts { denoise: true, upscale: false });
        assert_eq!(Cuts::new(2, ALL, true), Cuts { denoise: true, upscale: true });
        // Lo que no se usa no cuenta como efecto quitado.
        let plain = Look { denoise: 0.0, ..ALL };
        assert_eq!(Cuts::new(1, plain, true), Cuts { denoise: false, upscale: true });
        assert_eq!(Cuts::new(2, plain, false), Cuts::default());
        // La intensidad elegida nunca cambia.
        assert_eq!(Cuts::new(2, ALL, true).apply(ALL).intensity, ALL.intensity);
    }

    #[test]
    fn un_pico_suelto_no_cambia_nada() {
        let mut g = Governor::default();
        for _ in 0..50 {
            g.tick(1.5, 2);
            g.tick(0.5, 2);
        }
        assert_eq!(g.level, 0);
    }

    #[test]
    fn baja_con_carga_alta_y_se_recupera() {
        let mut g = Governor::default();
        (0..2).for_each(|_| g.tick(0.9, 2));
        assert_eq!(g.level, 1);
        (0..9).for_each(|_| g.tick(0.2, 2));
        assert_eq!(g.level, 1);
        g.tick(0.2, 2);
        assert_eq!(g.level, 0);
    }

    #[test]
    fn en_un_equipo_justo_no_oscila() {
        // Con el efecto la carga es 0,9; sin él, 0,2.
        let mut g = Governor::default();
        let mut changes = 0;
        for _ in 0..3600 {
            let before = g.level;
            g.tick(if g.level == 0 { 0.9 } else { 0.2 }, 1);
            changes += (g.level != before) as u32;
        }
        assert!(changes < 35, "{changes} cambios en una hora");
        assert_eq!(g.wait, LONGEST_WAIT);
    }

    #[test]
    fn se_adapta_si_se_apaga_un_efecto() {
        let mut g = Governor::default();
        (0..4).for_each(|_| g.tick(0.9, 2));
        assert_eq!(g.level, 2);
        g.tick(0.5, 1);
        assert_eq!(g.level, 1);
    }
}
