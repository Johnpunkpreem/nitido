// Efectos de Nítido.
//
// fs_escalar y la primera parte de fs_nitidez son adaptaciones a WGSL de EASU y RCAS,
// de AMD FidelityFX Super Resolution 1.0 (licencia MIT, ver LICENCIAS.md).

struct Ajustes {
    tam_entrada: vec2f,   // tamaño del video capturado
    tam_salida: vec2f,    // tamaño de la imagen final
    origen: vec2f,        // esquina de la imagen dentro de la ventana
    intensidad: f32,
    ruido: f32,
    comparar: f32,
    _r0: f32,
    _r1: f32,
    _r2: f32,
}

@group(0) @binding(0) var entrada: texture_2d<f32>;
@group(0) @binding(1) var original: texture_2d<f32>;
@group(0) @binding(2) var lineal: sampler;
@group(0) @binding(3) var<uniform> u: Ajustes;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

fn leer(p: vec2i) -> vec3f {
    let m = vec2i(textureDimensions(entrada)) - 1;
    return textureLoad(entrada, clamp(p, vec2i(0), m), 0).rgb;
}

fn luma(c: vec3f) -> f32 {
    return c.g + 0.5 * (c.r + c.b);
}

// ---------- Reducción de ruido: filtro bilateral 5x5 ----------

@fragment
fn fs_ruido(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = vec2i(pos.xy);
    let c = leer(p);
    // Se compara con un promedio de la zona: el propio centro también tiene ruido.
    var guia = c * 4.0;
    guia += 2.0 * (leer(p + vec2i(1, 0)) + leer(p + vec2i(-1, 0)) + leer(p + vec2i(0, 1)) + leer(p + vec2i(0, -1)));
    guia += leer(p + vec2i(1, 1)) + leer(p + vec2i(-1, 1)) + leer(p + vec2i(1, -1)) + leer(p + vec2i(-1, -1));
    // En un borde ese promedio mezclaría los dos lados: ahí manda el centro.
    guia = guia / 16.0;
    guia = mix(guia, c, smoothstep(0.10, 0.30, length(guia - c)));
    let sigma = 0.02 + 0.12 * u.ruido;
    let kr = 1.0 / (2.0 * sigma * sigma);
    var suma = vec3f(0.0);
    var pesos = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let s = leer(p + vec2i(x, y));
            let d = s - guia;
            let w = exp(-f32(x * x + y * y) * 0.15 - dot(d, d) * kr);
            suma += s * w;
            pesos += w;
        }
    }
    return vec4f(mix(c, suma / pesos, min(u.ruido * 2.0, 1.0)), 1.0);
}

// ---------- Escalado ----------

@fragment
fn fs_bilineal(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return vec4f(textureSampleLevel(entrada, lineal, pos.xy / u.tam_salida, 0.0).rgb, 1.0);
}

struct Borde { dir: vec2f, len: f32 }

fn borde(b: Borde, w: f32, a: f32, i: f32, c: f32, d: f32, e: f32) -> Borde {
    var r = b;
    let dx = d - i;
    let lx = clamp(abs(dx) / max(max(abs(d - c), abs(c - i)), 1e-5), 0.0, 1.0);
    let dy = e - a;
    let ly = clamp(abs(dy) / max(max(abs(e - c), abs(c - a)), 1e-5), 0.0, 1.0);
    r.dir += vec2f(dx, dy) * w;
    r.len += (lx * lx + ly * ly) * w;
    return r;
}

fn toma(acc: vec4f, off: vec2f, dir: vec2f, len: vec2f, lob: f32, clp: f32, c: vec3f) -> vec4f {
    let v = vec2f(dot(off, dir), dot(off, vec2f(-dir.y, dir.x))) * len;
    let d2 = min(dot(v, v), clp);
    var wb = 0.4 * d2 - 1.0;
    var wa = lob * d2 - 1.0;
    wb = 1.5625 * wb * wb - 0.5625;
    wa = wa * wa;
    let w = wb * wa;
    return acc + vec4f(c * w, w);
}

@fragment
fn fs_escalar(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let pp = pos.xy * u.tam_entrada / u.tam_salida - 0.5;
    let fp = floor(pp);
    let q = pp - fp;
    let o = vec2i(fp);

    let b = leer(o + vec2i(0, -1));
    let c = leer(o + vec2i(1, -1));
    let e = leer(o + vec2i(-1, 0));
    let f = leer(o);
    let g = leer(o + vec2i(1, 0));
    let h = leer(o + vec2i(2, 0));
    let i = leer(o + vec2i(-1, 1));
    let j = leer(o + vec2i(0, 1));
    let k = leer(o + vec2i(1, 1));
    let l = leer(o + vec2i(2, 1));
    let n = leer(o + vec2i(0, 2));
    let m = leer(o + vec2i(1, 2));

    let lf = luma(f);
    let lg = luma(g);
    let lj = luma(j);
    let lk = luma(k);
    var r = Borde(vec2f(0.0), 0.0);
    r = borde(r, (1.0 - q.x) * (1.0 - q.y), luma(b), luma(e), lf, lg, lj);
    r = borde(r, q.x * (1.0 - q.y), luma(c), lf, lg, luma(h), lk);
    r = borde(r, (1.0 - q.x) * q.y, lf, luma(i), lj, lk, luma(n));
    r = borde(r, q.x * q.y, lg, lj, lk, luma(l), luma(m));

    var dir = r.dir;
    let d2 = dot(dir, dir);
    if (d2 < 1.0 / 32768.0) {
        dir = vec2f(1.0, 0.0);
    } else {
        dir = dir / sqrt(d2);
    }
    var len = r.len * 0.5;
    len = len * len;
    let estirar = 1.0 / max(abs(dir.x), abs(dir.y));
    let len2 = vec2f(1.0 + (estirar - 1.0) * len, 1.0 - 0.5 * len);
    let lob = 0.5 - 0.29 * len;
    let clp = 1.0 / lob;

    var a = vec4f(0.0);
    a = toma(a, vec2f(0.0, -1.0) - q, dir, len2, lob, clp, b);
    a = toma(a, vec2f(1.0, -1.0) - q, dir, len2, lob, clp, c);
    a = toma(a, vec2f(-1.0, 1.0) - q, dir, len2, lob, clp, i);
    a = toma(a, vec2f(0.0, 1.0) - q, dir, len2, lob, clp, j);
    a = toma(a, vec2f(0.0, 0.0) - q, dir, len2, lob, clp, f);
    a = toma(a, vec2f(-1.0, 0.0) - q, dir, len2, lob, clp, e);
    a = toma(a, vec2f(1.0, 1.0) - q, dir, len2, lob, clp, k);
    a = toma(a, vec2f(2.0, 1.0) - q, dir, len2, lob, clp, l);
    a = toma(a, vec2f(2.0, 0.0) - q, dir, len2, lob, clp, h);
    a = toma(a, vec2f(1.0, 0.0) - q, dir, len2, lob, clp, g);
    a = toma(a, vec2f(1.0, 2.0) - q, dir, len2, lob, clp, m);
    a = toma(a, vec2f(0.0, 2.0) - q, dir, len2, lob, clp, n);

    let lo = min(min(f, g), min(j, k));
    let hi = max(max(f, g), max(j, k));
    return vec4f(clamp(a.rgb / a.w, lo, hi), 1.0);
}

// ---------- Nitidez y comparación ----------

@fragment
fn fs_nitidez(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let xy = pos.xy - u.origen;
    let uv = xy / u.tam_salida;
    if (u.comparar > 0.5) {
        let mitad = u.tam_salida.x * 0.5;
        if (abs(xy.x - mitad) < 1.0) { return vec4f(1.0); }
        if (xy.x < mitad) {
            return vec4f(textureSampleLevel(original, lineal, uv, 0.0).rgb, 1.0);
        }
    }

    let p = vec2i(floor(xy));
    let b = leer(p + vec2i(0, -1));
    let d = leer(p + vec2i(-1, 0));
    let e = leer(p);
    let f = leer(p + vec2i(1, 0));
    let h = leer(p + vec2i(0, 1));

    // RCAS: nitidez máxima que no recorta blancos ni negros.
    let mn = min(min(b, d), min(f, h));
    let mx = max(max(b, d), max(f, h));
    let toca_min = min(mn, e) / max(4.0 * mx, vec3f(1e-5));
    let toca_max = (1.0 - max(mx, e)) / min(4.0 * mn - 4.0, vec3f(-1e-5));
    let lrgb = max(-toca_min, toca_max);
    let lobulo = max(-0.1875, min(max(lrgb.r, max(lrgb.g, lrgb.b)), 0.0)) * min(u.intensidad, 1.0);
    // Por encima de 1 (nivel Extremo) RCAS sería inestable: se exagera su resultado.
    let extra = max(u.intensidad - 1.0, 0.0);
    let rcas = (lobulo * (b + d + f + h) + e) / (4.0 * lobulo + 1.0);
    let fina = rcas + (rcas - e) * extra;

    // Claridad: realce de radio mayor, proporcional al escalado, con halos limitados.
    let radio = 1.5 * max(u.tam_salida / u.tam_entrada, vec2f(1.0)) / u.tam_salida;
    var media = vec3f(0.0);
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(1.0, 0.0), 0.0).rgb;
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(-1.0, 0.0), 0.0).rgb;
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(0.0, 1.0), 0.0).rgb;
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(0.0, -1.0), 0.0).rgb;
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(0.7, 0.7), 0.0).rgb;
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(-0.7, 0.7), 0.0).rgb;
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(0.7, -0.7), 0.0).rgb;
    media += textureSampleLevel(entrada, lineal, uv + radio * vec2f(-0.7, -0.7), 0.0).rgb;
    let dif = luma(e - media / 8.0) * 0.5;
    let tope = 0.10 * u.intensidad + 0.08 * extra;
    let realce = clamp(dif * (0.9 * u.intensidad + 1.2 * extra), -tope, tope);

    // Al quitar ruido, no se marca el que queda en las zonas lisas: solo los bordes.
    let contraste = 0.5 * luma(max(mx, e) - min(mn, e));
    let borde_real = mix(1.0, smoothstep(0.05, 0.25, contraste), u.ruido);

    return vec4f(clamp(e + (fina - e + realce) * borde_real, vec3f(0.0), vec3f(1.0)), 1.0);
}
