# Nítido

**Español** · [English](README.en.md)

![Nítido: el mismo cuadro sin mejorar y mejorado](imagenes/portada-es.png)

*Dibujo de prueba de 360p ampliado a 1080p con los efectos de Nítido, en intensidad media. Con un video real, el resultado depende de su calidad.*

Mejora en vivo la imagen de VLC y otros reproductores de video en Windows: escalado FSR, nitidez y reducción de ruido, con intensidad ajustable.

Hecho en Rust; los efectos de imagen son shaders WGSL que se ejecutan en la gráfica.

**Descarga:** [Nitido-Windows.zip](https://github.com/Johnpunkpreem/nitido/releases/latest/download/Nitido-Windows.zip). Extrae `Nitido.exe` en una carpeta fija. Windows puede avisar de que el editor es desconocido, porque el programa no está firmado. También puedes [compilarlo](#compilar).

## Uso

1. Abre `Nitido.exe`. Queda junto al reloj; un clic en el icono abre el panel.
2. Abre un video en tu reproductor. Se mejora solo.
3. Para ampliarlo, deja el reproductor **en ventana** y pulsa `Ctrl+F10`. Si usas la pantalla completa del reproductor, él ya habrá ampliado el video y solo se mejoran nitidez y ruido.

<img src="imagenes/panel-es.png" width="400" alt="Panel de Nítido con la intensidad, la reducción de ruido, los atajos y el inicio con Windows">

| Atajo | Acción |
|---|---|
| `Ctrl+F9` | Activar o desactivar |
| `Ctrl+F10` | Pantalla completa (`Esc` o doble clic para salir) |
| `Ctrl+F11` | Comparar: original a la izquierda, mejorado a la derecha |
| `Ctrl+F7` / `Ctrl+F8` | Menos / más intensidad |

Al abrirse, Nítido busca los reproductores instalados y los añade a la lista. En **Reproductores** puedes desactivarlos sin quitarlos o repetir la búsqueda.

**Calidad automática:** Nítido mide cuánto tarda la gráfica en cada fotograma. Si no llega a tiempo, pausa primero la reducción de ruido y luego el escalado FSR, y los recupera cuando hay margen. La nitidez y la intensidad no cambian. Todas las opciones siguen disponibles: con *Usar todo igualmente*, o desmarcando la casilla, se aplican siempre.

**Iniciar con Windows:** marca esa casilla en el panel y Nítido quedará listo junto al reloj al encender el equipo, sin abrir su ventana. Viene desactivada.

Los ajustes se guardan por reproductor en `%APPDATA%\Nitido\ajustes.json`.

## Límites

- El video con protección DRM (Netflix, Disney+) se ve en negro al capturarlo.
- En pantalla completa de Nítido el teclado controla el reproductor, pero el ratón no.
- Probado con VLC, MPC-HC, el Reproductor multimedia de Windows 11, Windows Media Player, Stremio 5 y Asómate (hasta 4 cámaras; si abre una segunda ventana, esa no se mejora). Los demás están sin probar.
- En el Reproductor multimedia de Windows 11 se procesan y amplían también su barra de título y sus botones.
- HDR no está contemplado.

## Compilar

Requiere Rust y las herramientas de compilación de C++ de Visual Studio.

```powershell
cargo build --release
```

Para probar: `NITIDO_GPU=intel` fuerza una gráfica y `NITIDO_CARGA=4` finge que es cuatro veces más lenta.

## Código

| Archivo | Función |
|---|---|
| `src/players.rs` | Encuentra el reproductor y la zona del video |
| `src/detect.rs` | Busca los reproductores instalados |
| `src/bars.rs` | Detecta las franjas negras para recortarlas |
| `src/capture.rs` | Captura la ventana y la pasa a wgpu |
| `src/quality.rs` | Calidad automática |
| `src/render.rs`, `src/shaders.wgsl` | Efectos |
| `src/engine.rs` | Ventana superpuesta, atajos y bandeja |
| `src/panel.rs`, `src/settings.rs` | Panel y ajustes |
| `src/startup.rs` | Inicio con Windows |
| `src/messages.rs` | Idiomas y avisos |

## Apoya el proyecto

Nítido es gratis y no tiene anuncios. Si te sirve, puedes [invitarme un café en Ko-fi](https://ko-fi.com/johnpunkpreem) para ayudarme a crear más apps.
Dar una estrella a [este proyecto](https://github.com/Johnpunkpreem/nitido) también ayuda, y no cuesta nada.

## Licencia

[MIT](LICENSE). Componentes de otros autores: [LICENCIAS.md](LICENCIAS.md).
