<div align="center">

<img src="assets/kani-logo.svg" alt="Logo de Kani: sello con el kanji 蟹 (cangrejo)" width="128">

# Kani (蟹)

**Runtime de escritorio en Rust puro para shells QML**

[![Licencia AGPL-3.0](https://img.shields.io/badge/licencia-AGPL--3.0-blue?style=flat-square)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-orange?style=flat-square)](Cargo.toml)
[![wgpu](https://img.shields.io/badge/render-wgpu-6f42c1?style=flat-square)](https://wgpu.rs)
[![Wayland nativo](https://img.shields.io/badge/Wayland-nativo-16a34a?style=flat-square)](https://wayland.freedesktop.org)
[![Sin Qt](https://img.shields.io/badge/Qt-none-critical?style=flat-square)](#arquitectura)

[**English**](README.md) · [Español](README.es.md)

[Lo más destacado](#lo-más-destacado) · [Arquitectura](#arquitectura) · [Construir](#construir) · [Uso](#uso) · [Compatibilidad](#compatibilidad) · [Licencia](#licencia)

</div>

---

**Kani** ejecuta shells de escritorio escritas en **QML** con un binario Rust (`Kani`) que mantiene la **API de Quickshell 0.3.2**: mismo QML, mismo CLI y mismo IPC. El motor completo —parser y runtime QML/QuickJS, escena y renderer **wgpu**, cliente Wayland, servicios del escritorio y host de shell— es Rust puro: **sin Qt, sin cxx-qt, sin QRhi y sin bundle de Qt**. El cliente de referencia es [**Kabuto Shell**](https://github.com/leriart/kabuto-shell) (兜).

## Lo más destacado

| | |
| --- | --- |
| **Rust puro, cero Qt** | `Kani` enlaza sólo la libc/libm/libgcc del sistema. No hay `libQt6*`, `libQRhi`, `cxx-qt`, plugins QML ni Qt en el bundle. |
| **QML/JavaScript real** | Parser QML propio (`qml-syntax`), runtime reactivo con QuickJS (`qml-runtime`), imports/`qmldir`/`root:`/`qs.*`, singletons, componentes inline, `Loader`/`Repeater`/`ListModel`, animaciones con easing y layouts. |
| **Renderer wgpu** | Escena por ítems, rectángulos, gradientes, texto con swash, imágenes/SVG/iconos, `QtQuick.Shapes`, `MultiEffect`/blur/sombra, `ShaderEffect` WGSL, vídeo RGBA y capas offscreen recicladas. |
| **Wayland nativo** | Cliente `wayland-client` propio: `zwlr-layer-shell-v1`, xdg-shell/popups, DPR/fraccional, multi-monitor, máscaras de entrada, session lock, screencopy, idle/inhibitors, background-effect y protocolos Hyprland. |
| **Sesión multi-ventana** | `kani-session` y `kani-host` planifican y renderizan barra, dock, fondo, visualizador, esquinas, notch y popups por pantalla, con recarga/reciclado y reglas KWin. |
| **Servicios del escritorio** | MPRIS, UPower/PowerProfiles, notificaciones freedesktop, bandeja StatusNotifier/DBusMenu, Bluetooth (BlueZ), red (NetworkManager), polkit, PAM, PipeWire, greetd y `DesktopEntries`. |
| **QML de Quickshell** | `Quickshell` singleton, `ShellRoot`, `ShellScreen`, `Variants`, `Scope`, `LazyLoader`, `PersistentProperties`, `BoundComponent`, `Region`, `PopupAnchor`, `FileView`/`JsonAdapter`/`Process`/`SocketServer`/`IpcHandler`, `ObjectModel`/`ScriptModel`, etc. |
| **Compatible con la CLI de Quickshell** | Misma CLI (`-p/-c/-m`, `check`, `log`, `list`, `kill`, `ipc`, `--version`), mismos códigos de salida, mismas rutas de instancia XDG y mismas variables `KANI_*`/`QS_*`. |

## Arquitectura

```
QML (.qml / .js / qmldir)
  │
  ▼
qml-syntax ── parser QML en Rust puro
  │
  ▼
qml-runtime + kani-runtime ── objetos, bindings reactivos, QuickJS,
  │                             Quickshell & servicios QML, reload
  ├─ kani-quick ── items, anchors, layouts, texto, input, animaciones
  ├─ kani-render + kani-canvas ── wgpu, texto, shapes, efectos, vídeo, Canvas 2D
  ├─ kani-media ── FFmpeg CLI + imágenes/GIF/APNG
  ├─ kani-wayland + kani-session ── layer-shell, xdg, multi-monitor, DPR
  ├─ kani-host + kani-engine + kani-sdk ── ventanas, escenas, frames y modo librería
  ├─ kani-shell + kani-dbus-services + kani-dbus-extra
  ├─ kani-wm + kani-system-services ── WindowManager unificado, PAM/polkit/brillo
  └─ kani ── binario `Kani`: CLI, instancias, configuración, IPC, bundle
```

| Crate | Responsabilidad |
| --- | --- |
| `qml-syntax` | Parser declarativo QML (AST público, errores con línea/columna, corpus Kani+Kabuto). |
| `qml-runtime` | Modelo de objetos, bindings reactivos, JS (`MiniJs` + QuickJS opcional), imports, contenedores, layouts headless, animaciones. |
| `kani-runtime` | Objetos nativos Quickshell/Quickshell.\* y servicios QML sobre `qml-runtime`. |
| `kani-quick` | Núcleo QtQuick: árbol de ítems, anchors, layouts, medición de texto, input/handlers, animaciones, estados/transiciones. |
| `kani-render` | Escena y renderer **wgpu 27**: rects, texto, imágenes, Shapes, gradientes, efectos, shaders WGSL, vídeo, stats. |
| `kani-canvas` | Canvas 2D (API JS grabada + rasterizado tiny-skia) para `Canvas`. |
| `kani-media` | Backend multimedia sin Qt: FFmpeg CLI, imágenes/GIF/APNG, `MediaHub` con refcount/caché. |
| `kani-wayland` | Cliente Wayland puro: layer-shell, xdg-shell, popups, outputs, DPR, protocolos; `SurfaceHandle`. |
| `kani-session` | Planificador headless de ventanas por rol/pantalla, reload, hotplug, Modo Gaming/fullscreen, perfil Kabuto. |
| `kani-host` | Une sesión Wayland + superficies + renderers wgpu por ventana y bucle de frames. |
| `kani-engine` | Puente QML → escena wgpu (`QmlDocument`), preprocesado de enums, harness headless. |
| `kani-shell` | Modelos de ventana, IO puro (`FileView`, `Process`, sockets, IPC), servicios y contratos multimedia. |
| `kani-dbus-services` | Clientes/servidor D-Bus reales con zbus: MPRIS, UPower/PowerProfiles, notificaciones. |
| `kani-dbus-extra` | Adaptadores D-Bus para bandeja/DBusMenu, NetworkManager, BlueZ y portapapeles. |
| `kani-wm` | `Quickshell.WindowManager` unificado con proveedores Hyprland, Sway/i3, Niri, ext-workspace y estático. |
| `kani-system-services` | PAM por subproceso seguro, agente Polkit y brillo sysfs/DDC con backends inyectables. |
| `kani-sdk` | Modo biblioteca tipo «LibQuickshell»: ciclo de vida, carga/recarga, hooks nativos, IPC y assets. |
| `kani-conformance` | Inventario API Quickshell, corpus, smoke tests headless, oráculo JSON, soak/fugas, métricas/regresiones. |
| `kani-bench` | Arnés de benchmarks headless reproducible (parseo, caché de arranque, Loader asíncrono, render wgpu, memoria, huella). |
| `kani` | Binario `Kani` y CLI compatible (config XDG, instancias, logs, check, lanzamiento headless/Wayland). |

Documentación de referencia:

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — arquitectura, pipeline y ciclo de vida (inglés).
- [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) — superficie Quickshell 0.3.2 y límites (inglés).
- [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md) — metodología, resultados medidos, esquema JSON y comparativas (inglés).
- [`docs/es/ARCHITECTURE.md`](docs/es/ARCHITECTURE.md), [`docs/es/COMPATIBILITY.md`](docs/es/COMPATIBILITY.md) y [`docs/es/BENCHMARKS.md`](docs/es/BENCHMARKS.md) — resúmenes en español.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — guía de contribución, layout del workspace y reglas de tests headless (inglés).

## Rendimiento y comparativas

Medido con el arnés headless reproducible [`kani-bench`](crates/kani-bench/README.md) en release (`--runs 3 --frames 30`, AMD Ryzen 7 5700G, 16 hilos, 15.5 GiB RAM, NVIDIA GTX 1050 Ti Vulkan / driver 580.196.11). Reproducible con `sh scripts/bench.sh`; metodología, entorno y esquema JSON completos en [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md) y resumen en [`docs/es/BENCHMARKS.md`](docs/es/BENCHMARKS.md).

| Benchmark | Resultado |
| --- | --- |
| Parseo QML | 327 ficheros / 3.56 MB en 34.0 ms (~99.9 MB/s), 0 fallos (134 Kani + 193 Kabuto) |
| Arranque con caché AST en disco | `theme/SpectrumFeed.qml` 1.392 ms frío / 1.096 ms caliente (0 parses); `shell.qml` completo de Kabuto 1.68 s frío / 1.42 s caliente (2.236 objetos, 8.759 bindings, 93 timers) |
| `Loader` asíncrono con time-slicing | 64 hijos: presupuesto 1 = 66 ticks, 4 = 17, 16 = 5 (máximo de objetos por tick acotado); síncrono bloquea en 1 tick |
| Renderer wgpu offscreen | 1280x720, 57 nodos: 1.227 ms/frame estable (815 FPS), primer frame 18.63 ms, 16 draw calls, 11 texturas, 39.0 MB VRAM estimada |
| Cotas y reclaim de cachés | El reclaim oculto libera 35.5 MB de glifos/atlas/imágenes/texturas/capas; las cotas estrictas se cumplen (`within_limits: true`, evicción LRU de glifos e imágenes) |
| Huella del binario | Binario release `Kani` 10.02 MiB, 5 dependencias del sistema (`libc`, `libm`, `libgcc_s`, `ld-linux`, vdso), sin Qt/QRhi |

### Comparativa real con Kabuto Shell (medido)

Prueba en una sesión Wayland virtual aislada (`kwin_wayland --virtual`, 2 x 1920x1080, escala Qt 1.25, bus de sesión privado, config/caché de Kabuto copiadas, ventana `/proc` de 8 s muestreada cada 0,5 s con `kabuto-shell/scripts/bench-kani.py`). Ambos runtimes cargaron el mismo checkout de Kabuto Shell y la misma configuración de fondo de vídeo H.264 4K.

| Métrica | Quickshell 0.3.2 (C++ original) | Kani 0.1.1 (Rust puro) |
| --- | ---: | ---: |
| Arranque hasta `Configuration Loaded` | 1,98 s | 8,57 s |
| RSS media / máx | 1637 / 1930 MiB | 741 / 742 MiB |
| PSS media | 1514 MiB | 691 MiB |
| RSS privada (última muestra) | 1764 MiB | 665 MiB |
| Hilos | 121 | 13 |
| CPU (un núcleo, ventana de 8 s) | 47,2% | 9,3% |
| FDs de medios abiertos | 4 | 0 |
| Salida renderizada | UI completa de Kabuto (barras, dock, fondo de vídeo) | barras, dock, esquinas y textos visibles; faltan frames de vídeo/visualizador |

Esta prueba valida el contexto GPU compartido (`GpuShared`), anchors/layout/texto implícito de QtQuick, streaming asíncrono de `Process`/collectors y render sólo en frames sucios: memoria y CPU quedan muy por debajo de Quickshell, mientras el arranque en frío aún lo limita la carga QML/JS y la entrega de frames de vídeo está pendiente. La tabla headless anterior es la base reproducible; detalles y línea base histórica Qt en [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

## Instalación

Los bundles Linux x86_64 se publican en GitHub Releases. Instala o actualiza sin root:

```sh
curl -fsSL https://raw.githubusercontent.com/leriart/Kani/main/scripts/install.sh | sh
```

El instalador coloca el bundle en `${XDG_DATA_HOME:-$HOME/.local/share}/kani`, enlaza `Kani` en `~/.local/bin`, verifica el SHA-256 e imprime un aviso de PATH. Acepta `--version`, `--prefix`, `--bin-dir`, `--dry-run`, `--yes` y `--uninstall` (con `--purge` opcional para borrar config/caché/estado de usuario).

## Construir

Dependencias mínimas: `cargo`/`rustc` (Rust 2024), `git`, `tar`, `gzip`, `sha256sum`; opcionales `ffmpeg`/`ffprobe` para vídeo y `ldd` para verificación. Funciona con el toolchain del sistema; no requiere Qt, CMake ni headers privados.

```sh
# binario de desarrollo
cargo build --release -p kani
target/release/Kani --version

# tests completos (headless, sin display/audio/compositor/sesión D-Bus)
cargo test --workspace

# script de pruebas + verificación sin Qt + smoke QML aislado
sh scripts/test.sh

# bundle reproducible en dist/ (bin/Kani + licencias/NOTICE/assets + checksums SHA-256)
sh scripts/bundle.sh dist
```

El bundle resultante (`dist/kani-<versión>-x86_64.tar.gz`, `.sha256` y `SHA256SUMS`) es autocontenido respecto a Kani: sólo enlaza bibliotecas del sistema (glibc, etc.). `scripts/check-no-qt.sh [BINARIO]` verifica que el workspace, `Cargo.lock` y el binario no arrastran Qt/QRhi/cxx-qt.

## Uso

| Comando | Efecto |
| --- | --- |
| `Kani -p /ruta/a/la/shell` | Lanza la shell (ventana Wayland si hay display; si no, smoke headless) |
| `Kani -c nombre` | Lanza la configuración `~/.config/quickshell/<nombre>/shell.qml` |
| `Kani -p /ruta/a/la/shell -d` | Lanza en segundo plano (`--daemonize`) |
| `Kani -p /ruta/a/la/shell check` | Parsea/valida todo el QML alcanzable sin arrancar |
| `Kani list [-a] [-j]` | Lista instancias vivas (registro `$XDG_RUNTIME_DIR/quickshell`) |
| `Kani kill [-i id] [-p pid]` | Detiene una instancia |
| `Kani log [archivo] [-t N] [-f]` | Lee el log de una instancia |
| `Kani ipc show\|call\|wait\|listen\|prop get` | IPC de instancias por socket Unix |
| `Kani memory` · `Kani frames` · `Kani ui` | Consultas de diagnóstico de la instancia |

| Variable | Valores | Efecto |
| --- | --- | --- |
| `KANI_ENGINE` | `rs` (defecto) | Motor Rust; `qt` avisa y cae a `rs` en este build |
| `KANI_HEADLESS` | `1` | Fuerza carga/ticks headless sin abrir ventana |
| `KANI_TICKS` | entero (3) | Ticks deterministas del smoke headless |
| `KANI_ENV_OVERRIDE` | `K=V ...` | Sobrescribe entorno de la shell |
| `KANI_GPU_VENDOR` | `0x10de`, `0x1002`, ... | Fuerza vendor de la sonda GPU |
| `QS_APP_ID`, `QS_ICON_THEME`, `QS_CONFIG_PATH`, `QS_CONFIG_NAME`, `QS_MANIFEST` | texto | Compatibilidad Quickshell |
| `QS_*` / `KANI_*` | ver `Kani --help` y docs | Alias y opciones heredadas |

Los pragmas `//@ pragma` (`Env`, `DefaultEnv`, `AppId`, `ShellId`, `DataDir`, `StateDir`, `CacheDir`, `IconTheme`, `DropExpensiveFonts`, `Internal`, etc.) se parsean con la misma semántica que Quickshell.

## Compatibilidad

Kani sigue la API de **Quickshell 0.3.2** (mismos tipos/propiedades/señales, objetos adjuntos, reload y CLI/IPC) y cubre el contrato QML/QtQuick que usan las shells reales. La superficie y el estado detallados están en [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md). Los módulos opcionales de Qt (Controls, Dialogs, Kirigami/Plasma, WebEngine, etc.) quedan fuera del núcleo puro y se delimitan allí.

Los tests corren siempre en modo headless y aislado: sin display, sin audio, sin compositor Wayland, sin bus de sesión real y sin escribir fuera de directorios temporales. Las pruebas de servicios que necesitan D-Bus usan un bus aislado si `dbus-daemon` está disponible y se omiten limpiamente si no.

## Licencia

**AGPL-3.0-only** (ver [`LICENSE`](LICENSE)). Kani nace como línea propia a partir de `qs-rs` (snowarch/Hikari) y porta la semántica de **Quickshell** (outfoxxed); la procedencia, conversión de licencias y atribuciones (incluido el parser semilla de `qmlrs`, MIT) están en [`NOTICE`](NOTICE). El nombre **Kani**, el kanji 蟹 y el logo de [`assets/`](assets/) son identidad original del proyecto.

<div align="center">
<sub>RUST // QUICKJS // WGPU // WAYLAND // AGPL-3.0</sub>
</div>
