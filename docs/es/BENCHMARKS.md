# Benchmarks (resumen en español)

`kani-bench` es el arnés headless reproducible para `qml-syntax`,
`qml-runtime`, `kani-runtime`, `kani-render` y el binario `Kani`. No usa
display, audio, compositor ni bus de sesión; los árboles temporales viven en
`TMPDIR` y se limpian. Esquema JSON estable (`schema_version: 1`); referencia
completa en [`../../crates/kani-bench/README.md`](../../crates/kani-bench/README.md).

## Ejecutar

```sh
sh scripts/bench.sh
sh scripts/bench.sh --quick --json --output /tmp/kani-bench.json
cargo test -p kani-bench
```

## Resultados medidos (release, modo full)

Entorno actual: Freedesktop SDK 26.08 x86_64, AMD Ryzen Z1 Extreme (16 hilos),
11.4 GiB RAM, rustc 1.97.1, release con fat LTO, wgpu Vulkan RADV PHOENIX
(Mesa 26.2.8). Los números GPU dependen del adaptador.

| Sección | Resultado |
| --- | --- |
| Parseo corpus | 208 ficheros / 3.32 MB en 30.33 ms (~104.3 MB/s), 0 fallos (15 Kani + 193 Kabuto) |
| Arranque SpectrumFeed | 5.687 ms frío / 4.504 ms caliente (94 objetos, 28 bindings, 1 timer) |
| Arranque Kabuto `shell.qml` | **417.63 ms frío / 393.07 ms caliente** (5,073 objetos, 8,745 bindings, 93 timers); objetivo < 1.98 s cumplido |
| `Loader` asíncrono (64 hijos) | presupuesto 1/4/16 = 66/17/5 ticks; máx objetos/tick 1/4/16; síncrono 1 tick |
| Renderer headless 1280x720 | 57 nodos; 9.196 ms/frame (108.7 FPS); primer frame 30.10 ms; 16 draw calls, 11 texturas, 39.04 MB VRAM estimada; RSS 114.8 MiB |
| Cotas y reclaim | reclaim oculto libera 35,495,117 B; límites estrictos `within_limits: true` |
| Soak renderer | 6 ciclos x 3 frames, 100 nodos: texturas 13→13, bytes de textura y VRAM sin crecimiento, RSS estable, `within_bounds: true` |
| Huella binario | `Kani` release 18.04 MiB, 5 dependencias del sistema (`libc`, `libm`, `libgcc_s`, `ld-linux`, vdso), sin Qt/QRhi |

El arranque QML headless completo de Kabuto bajó de 1.68 s/1.42 s a
~0.42 s/~0.39 s con la caché de plantillas QML en memoria, caché de rutas/
`qmldir`, metadata `Rc` y precarga paralela determinista. La carga debug de
Kabuto full-shell está en ~2.08-2.23 s y `Kani check` en ~0.591 s.

## Comparativa real con Kabuto Shell — Quickshell 0.3.2 vs Kani 0.1.1

Medida en la sesión Wayland viva de SteamOS 3.9.10 (KDE Wayland, KWin 6.7.3,
un display, AMD Ryzen Z1 Extreme / RADV PHOENIX, Mesa 26.2.0-devel, 12.2 GB
RAM) con la configuración instalada de Kabuto Shell
(`/home/deck/.config/quickshell/kabuto/shell.qml`, 193 ficheros QML). Ambos
runtimes se arrancaron como `kabuto-shell.service` y se muestrearon 10 s cada
0.5 s con el arnés `/proc` de Kabuto (`scripts/bench-kani.py`). Los JSON
crudos y el resumen están en [`../benchmarks/`](../benchmarks/):
`quickshell-vs-kani-0.1.1.json`, `quickshell-0.3.2-live-fresh.json`,
`quickshell-0.3.2-live-longrun.json` y `kani-0.1.1-live.json`.

| Métrica | Quickshell 0.3.2 C++ (fresco, 48 s) | Quickshell 0.3.2 C++ (larga, 1 h 28 min) | Kani 0.1.1 (vivo, 95 s / 57 s tras listo) |
| --- | ---: | ---: | ---: |
| Arranque a listo | 1.214 s a `Configuration Loaded` | — | 35.846 s reinicio → IPC lista (35.8–38.5 s) |
| Spawn tras reinicio | 0.652 s | — | 0.261 s |
| RSS media / máx | 898.5 / 908.2 MiB | 355.4 / 359.8 MiB | 412.1 / 413.6 MiB |
| PSS media | 870.5 MiB | 335.0 MiB | 404.1 MiB |
| Pico VmHWM | 1155.8 MiB | 747.2 MiB | 413.6 MiB |
| Hilos (pico) | 127 | 130 | 41 (39 estables) |
| CPU (1 núcleo, 10 s) | 32.30% | 33.91% | 108.10% |
| FDs de vídeo/imagen | 2 | 2 | 0 |

Lectura: a tiempo de vida fresco comparable Kani usa ~2.2× menos RSS/PSS y
~3.1× menos hilos (pico RSS ~2.8× menor), pero ~3.2× más CPU (~108% de un
núcleo vs ~32–34%) y un arranque vivo mucho más lento (~36 s vs ~1.2 s;
la carga headless release sigue en ~0.4 s). Quickshell de larga duración baja a
~355 MiB RSS, por eso se incluye esa referencia. Es una medición de una sola
máquina con la sesión KDE normal activa; falta comparación visual E2E y
perfilar el arranque de ~36 s de Kani. La referencia histórica en sesión
virtual aislada (1.98 s vs 8.57 s; 1637 vs 741 MiB; 47.2% vs 9.3% CPU) queda
superada por esta tabla viva.

Los objetivos de arranque headless (< 1.98 s) se cumplen (417.6 ms frío),
`cargo test --workspace` pasa y `Kani check` sobre Kabuto da 193 ficheros, 0
errores. Detalles completos en [`../BENCHMARKS.md`](../BENCHMARKS.md).
