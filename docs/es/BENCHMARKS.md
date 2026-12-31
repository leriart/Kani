# Benchmarks (resumen en español)

`kani-bench` es el arnés de benchmarks **headless** y reproducible del motor
Rust puro de Kani. Mide parseo del corpus QML, arranque en frío/caliente con la
caché AST en disco de `qml-runtime`, time-slicing de `Loader` asíncrono,
renderizado wgpu offscreen, cotas/recuperación de cachés del renderer y huella
del binario/fuentes. No toca display, audio, compositor, bus de sesión ni
directorios de usuario; los temporales viven bajo `TMPDIR` y se borran.

## Ejecutar

```sh
sh scripts/bench.sh                         # todas las secciones, tablas
sh scripts/bench.sh --quick --json --output /tmp/bench.json
cargo test -p kani-bench                    # tests headless, sin umbrales de reloj
```

Opciones: `--json`, `--quick`, `--runs N`, `--frames N`, `--output FILE`,
`--kani-root PATH`, `--kabuto-root PATH`, `--binary PATH`, `--qt-bundle PATH`,
`--no-shell`. Secciones: `all`, `parse`, `startup`, `async`, `render`,
`memory`, `footprint`. Esquema JSON versionado (`schema_version: 1`) y
documentado en [`crates/kani-bench/README.md`](../../crates/kani-bench/README.md).

## Resultados medidos (release, modo full)

Entorno: Freedesktop SDK 26.08 (Flatpak runtime), kernel `7.3.11-arch1-2`,
AMD Ryzen 7 5700G (16 hilos), ~15.5 GiB RAM, `rustc 1.100.0`, adapter wgpu
NVIDIA GeForce GTX 1050 Ti (Vulkan, DiscreteGpu, driver NVIDIA 580.196.11).

- **Parseo (lectura + parse, mediana de 3):** Kani 134 ficheros / 254,365 B en
  2.72 ms (89.1 MB/s); Kabuto 193 ficheros / 3,309,533 B en 31.29 ms
  (100.9 MB/s); total 327 ficheros / 3.56 MB en 34.01 ms (~99.9 MB/s), 0 fallos.
- **Startup/caché:** `theme/SpectrumFeed.qml` frío 1.392 ms vs caliente
  1.096 ms (frío: 3 misses/3 parses; caliente: 4 hits/0 parses, 28 objetos,
  28 bindings, 1 timer). `shell.qml` completo con `kani-runtime` 1 pantalla
  (1 run): frío 1,683.9 ms vs caliente 1,421.1 ms (15.6% menos; 2,236 objetos,
  8,759 bindings, 93 timers; 52 parses en frío, 3,991 hits en caliente).
- **Async Loader (64 hijos):** presupuesto 1 -> 66 ticks / 0 pausas / máx 1
  objeto por tick (0.417 ms); presupuesto 4 -> 17 ticks / máx 4 (0.378 ms);
  presupuesto 16 -> 5 ticks / máx 16 (0.375 ms); síncrono -> 0 ticks, 65
  objetos de una vez (0.256 ms). Presupuesto 0: 4 ticks pausado sin avanzar;
  al subir a 1 completa en 66 ticks.
- **Renderer (1280x720, 57 nodos, 30 frames x 3):** primer frame 18.63 ms;
  mediana 1.227 ms/frame (815.1 FPS); 16 draw calls, 11 texturas, 38.96 MB de
  texturas, VRAM estimada 39.02 MB; RSS de proceso 346.8 MiB; picos de caché
  glyph 16,947 B, atlas 16 MiB (1 página), imágenes CPU 65,536 B, pool de capas
  18.43 MB.
- **Memoria/cotas:** stress por defecto (98 nodos x 2 frames) 55.94 MB
  residentes antes de reclaim; reclaim oculto libera 35.47 MB y deja a cero
  glyph CPU/atlas/imágenes/texturas/pool. Con cotas estrictas (glyph 4 KiB,
  atlas 128x128, imagen CPU 32 KiB, texturas 64 KiB, pool 2 capas/1 MiB):
  `within_limits: true`, glyph 1,928 B pico 4,096 B (16,794 evicciones),
  imagen CPU 32,768 B (2 evicciones).
- **Huella:** binario release `kani` 10,503,760 B (10.02 MiB); 5 dependencias
  `ldd` (libc/libm/libgcc/vdso), sin Qt; 20 crates y 274 ficheros / 129,661
  líneas de fuente. Referencia histórica del bundle Qt: 58 MiB documentados
  (`source: documented_reference`, archivo local ausente) -> binario ~17.3%
  del tamaño (~82.7% menor).

## Comparativa real con Kabuto Shell (sesión Wayland aislada)

Medición real de Kabuto Shell contra Quickshell 0.3.2 original (C++) en una
sesión Wayland virtual aislada: `kwin_wayland --virtual`, dos salidas
1920x1080, escala Qt 1.25, bus de sesión privado, copia de
`~/.config/kabuto` y `~/.cache/kabuto`, mismo checkout de Kabuto Shell y fondo
de vídeo H.264 4K. Muestreo de 8 s cada 0,5 s con
`kabuto-shell/scripts/bench-kani.py --pid`.

| Métrica | Quickshell 0.3.2 C++ | Kani 0.1.1 Rust puro |
| --- | ---: | ---: |
| Arranque hasta `Configuration Loaded` | 1,98 s | 8,57 s |
| RSS media / máx | 1637 / 1930 MiB | 741 / 742 MiB |
| PSS media | 1514 MiB | 691 MiB |
| RSS privada (última muestra) | 1764 MiB | 665 MiB |
| Hilos | 121 | 13 |
| CPU (un núcleo, ventana de 8 s) | 47,2% | 9,3% |
| FDs de medios abiertos | 4 | 0 |
| Salida renderizada | UI completa de Kabuto | barras, dock, esquinas y textos visibles; faltan frames de vídeo/visualizador |

Valida el dispositivo/pipelines/fuentes wgpu compartidos, anchors/layout/texto
implícito, streaming asíncrono de `Process` y render sólo en frames sucios:
Kani usa ~45% del RSS medio y ~19% de la CPU medida de Quickshell en esta carga.
El arranque en frío aún es más lento por la evaluación QML/JS y la entrega de
frames de vídeo está pendiente. Los números headless de `kani-bench` siguen
siendo la base reproducible.

## Comparación con líneas base históricas (shell viva)

La línea base histórica documentada (ventana de 8 s de `/proc` con Kabuto
Shell, 2 monitores, fondo de vídeo y visualizador) era: Quickshell C++ ~1124.6
MiB RSS, 63 hilos, 18.5% de CPU de un núcleo y 2 decodificadores; Kani línea Qt
~640 MiB RSS, 49 hilos, 7.4% CPU y 1 decodificador; bundle Qt ~58 MiB.

Son mediciones de **shell viva** con otra carga, no comparables directamente
con microbenchmarks headless. `kani-bench` no mide métricas GUI actuales ni las
inventa; para comparar sesión gráfica usar el arnés `/proc` externo. En
headless, el renderer de 1280x720 rinde 1.227 ms/frame en la GTX 1050 Ti
(Vulkan) y el arranque caliente del `shell.qml` completo es 1.42 s en 1
pantalla.

## Limitaciones

- Sin Wayland/compositor, frame pacing real, entrada, D-Bus, multi-monitor ni
  decodificación de vídeo.
- `peak_rss_bytes` es `VmHWM` global del proceso (acumulado entre secciones en
  `all`); `render.rss_bytes` es RSS del proceso, no de un proceso aislado.
- Los números GPU dependen del adapter/driver; adaptadores software son mucho
  más lentos. El texto depende de las fuentes del sistema.
- Kabuto es un checkout externo: sus diagnósticos (1 error en este checkout) se
  reportan tal cual. Sin Kabuto o sin adapter wgpu se omite limpiamente con
  exit 0.
