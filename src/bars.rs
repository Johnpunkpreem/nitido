//! Detecta las franjas negras alrededor del video para no ampliarlas a pantalla completa.

/// Hasta este valor (de 255) un píxel cuenta como negro.
const BLACK: u8 = 20;
/// Se ignoran las puntas de cada línea: las ventanas de Windows 11 tienen esquinas redondeadas.
const CORNER: usize = 14;
const STEP: usize = 6;
/// Lecturas iguales seguidas antes de recortar más.
const STABLE: u32 = 3;
/// Límite de ampliaciones, para que unos subtítulos sobre la franja no muevan la imagen sin parar.
const MAX_GROWTHS: u32 = 3;

/// Píxeles que sobran a cada lado, siempre iguales a izquierda y derecha, y arriba y abajo.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Bars {
    pub x: u32,
    pub y: u32,
}

/// Mide las franjas de una imagen BGRA. `None` si toda la imagen es negra.
pub fn measure(data: &[u8], pitch: usize, w: usize, h: usize) -> Option<Bars> {
    if w <= CORNER * 3 || h <= CORNER * 3 {
        return Some(Bars::default());
    }
    let black = |x: usize, y: usize| {
        let i = y * pitch + x * 4;
        data[i..i + 3].iter().all(|&c| c <= BLACK)
    };
    let row = |y: usize| (CORNER..w - CORNER).step_by(STEP).all(|x| black(x, y));
    let col = |x: usize| (CORNER..h - CORNER).step_by(STEP).all(|y| black(x, y));

    let top = (0..h).find(|&y| !row(y))?;
    let bottom = (0..h).find(|&y| !row(h - 1 - y))?;
    let left = (0..w).find(|&x| !col(x)).unwrap_or(0);
    let right = (0..w).find(|&x| !col(w - 1 - x)).unwrap_or(0);
    // Una escena oscura puede parecer una franja enorme: nunca se recorta más de esto.
    let limit = |a: usize, b: usize, size: usize| {
        let n = a.min(b);
        if n * 10 > size * 3 { 0 } else { n as u32 }
    };
    Some(Bars { x: limit(left, right, w), y: limit(top, bottom, h) })
}

/// Decide cuándo cambiar el recorte: reduce al momento y amplía solo si es estable.
#[derive(Default)]
pub struct Trimmer {
    pub current: Bars,
    candidate: Bars,
    repeats: u32,
    growths: u32,
}

impl Trimmer {
    pub fn observe(&mut self, seen: Option<Bars>) {
        let Some(seen) = seen else { return };
        // Hay imagen donde se estaba recortando: se deja de cortar enseguida.
        self.current.x = self.current.x.min(seen.x);
        self.current.y = self.current.y.min(seen.y);

        let near = |a: u32, b: u32| a.abs_diff(b) <= 2;
        if near(seen.x, self.current.x) && near(seen.y, self.current.y) {
            self.repeats = 0;
        } else if self.repeats > 0
            && near(seen.x, self.candidate.x)
            && near(seen.y, self.candidate.y)
        {
            self.candidate.x = self.candidate.x.min(seen.x);
            self.candidate.y = self.candidate.y.min(seen.y);
            self.repeats += 1;
        } else {
            self.candidate = seen;
            self.repeats = 1;
        }
        if self.repeats >= STABLE && self.growths < MAX_GROWTHS {
            self.current = self.candidate;
            self.repeats = 0;
            self.growths += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Imagen gris con franjas negras del tamaño indicado.
    fn image(w: usize, h: usize, x: usize, y: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for j in y..h - y {
            for i in x..w - x {
                v[(j * w + i) * 4..][..3].fill(120);
            }
        }
        v
    }

    #[test]
    fn mide_las_franjas() {
        let m = |x, y| measure(&image(400, 300, x, y), 1600, 400, 300);
        assert_eq!(m(0, 0), Some(Bars { x: 0, y: 0 }));
        assert_eq!(m(0, 40), Some(Bars { x: 0, y: 40 }));
        assert_eq!(m(30, 0), Some(Bars { x: 30, y: 0 }));
        assert_eq!(measure(&vec![0; 400 * 300 * 4], 1600, 400, 300), None);
    }

    #[test]
    fn ignora_las_esquinas_y_las_escenas_oscuras() {
        let mut v = image(400, 300, 0, 40);
        v[299 * 1600..][..12].fill(255); // esquina de la ventana
        assert_eq!(measure(&v, 1600, 400, 300), Some(Bars { x: 0, y: 40 }));
        // Solo un objeto pequeño en el centro: no son franjas.
        assert_eq!(measure(&image(400, 300, 180, 130), 1600, 400, 300), Some(Bars::default()));
    }

    #[test]
    fn recorta_solo_si_es_estable_y_corrige_al_momento() {
        let bars = Bars { x: 0, y: 40 };
        let mut t = Trimmer::default();
        t.observe(Some(bars));
        t.observe(Some(bars));
        assert_eq!(t.current, Bars::default());
        t.observe(None); // un fundido a negro no cambia nada
        t.observe(Some(bars));
        assert_eq!(t.current, bars);
        t.observe(Some(Bars { x: 0, y: 5 })); // subtítulo sobre la franja
        assert_eq!(t.current, Bars { x: 0, y: 5 });
    }

    #[test]
    fn no_oscila_sin_fin_con_subtitulos() {
        let mut t = Trimmer::default();
        for _ in 0..20 {
            (0..4).for_each(|_| t.observe(Some(Bars { x: 0, y: 40 })));
            t.observe(Some(Bars::default()));
        }
        (0..10).for_each(|_| t.observe(Some(Bars { x: 0, y: 40 })));
        assert_eq!(t.current, Bars::default());
    }
}
