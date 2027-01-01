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

## Comparativa real con Kabuto Shell (histórica)

La comparativa en sesión Wayland virtual aislada (`kwin_wayland --virtual`,
2x1920x1080, escala 1.25, bus privado, muestreo `/proc` de 8 s) se realizó en
hardware anterior y **no se ha re-medido** en el entorno headless actual (sin
compositor). Los valores se conservan como diagnóstico histórico:

| Métrica | Quickshell 0.3.2 | Kani 0.1.1 histórico |
| --- | ---: | ---: |
| Arranque hasta `Configuration Loaded` | 1.98 s | 8.57 s |
| RSS media / máx | 1637 / 1930 MiB | 741 / 742 MiB |
| PSS media | 1514 MiB | 691 MiB |
| Hilos | 121 | 13 |
| CPU (un núcleo, 8 s) | 47.2% | 9.3% |
| FDs de medios | 4 | 0 |

Los objetivos de arranque (< 1.98 s) se cumplen en el arnés headless release
(417.6 ms frío). Las fases 2-7 completaron además vídeo real, Canvas/efectos,
shaping, servicios, adaptadores Qt, GPU compartida y soak sin fugas. La tabla
headless anterior es la base reproducible; detalles completos en
[`../BENCHMARKS.md`](../BENCHMARKS.md).
