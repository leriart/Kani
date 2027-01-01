# Arquitectura de Kani

Resumen en español; la versión inglesa de referencia es
[`../ARCHITECTURE.md`](../ARCHITECTURE.md).

Kani es un runtime de escritorio en Rust puro para shells QML. Expone la CLI
compatible con Quickshell, la API QML de **Quickshell 0.3.2** y un host Wayland
multiventana, sin Qt, cxx-qt, QRhi ni bundle de Qt.

## Capas y crates

| Capa | Crates | Responsabilidad |
| --- | --- | --- |
| Frontend QML | `qml-syntax`, `qml-runtime` | Parser/AST, valores dinámicos, objetos y propiedades observables, bindings reactivos, imports, `MiniJs` y QuickJS opcional, contenedores y layouts headless |
| Núcleo QML→escena | `kani-engine` | Preprocesado de enums y puente `QmlDocument` hacia `kani-render::Scene`; shell offscreen |
| Modelo QtQuick | `kani-quick` | Árbol de ítems, anchors, layouts, texto, input, animaciones y estados |
| Render y medios | `kani-render`, `kani-canvas`, `kani-media` | Renderer `wgpu 27` (texto, imágenes, formas, gradientes, efectos, shaders WGSL, vídeo, cachés); Canvas 2D; FFmpeg CLI e imágenes/GIF/APNG |
| API de shell e IO | `kani-shell`, `kani-runtime` | Modelos de ventana/IO/servicios y registro de tipos; singleton `Quickshell`, `Variants`, `Quickshell.Io` y objetos de servicio QML |
| Plataforma y sesión | `kani-wayland`, `kani-session`, `kani-host` | Cliente/estado Wayland (layer-shell, xdg-shell, popups, DPR, máscaras); planificador multiventana y recarga; host con un renderer por ventana |
| Servicios | `kani-dbus-services`, `kani-dbus-extra`, `kani-wm`, `kani-system-services` | MPRIS/UPower/notificaciones, bandeja/DBusMenu/NetworkManager/BlueZ, WindowManager unificado, PAM/polkit/brillo/portapapeles |
| SDK y binario | `kani-sdk`, `kani` | Ciclo de vida embebido, recarga, hooks, reload de shaders; binario `Kani` |
| Conformidad | `kani-conformance`, `kani-bench` | Corpus QML, inventario, smoke headless, oráculo JSON, soak/fugas y benchmarks headless |

`scripts/check-no-qt.sh` comprueba que manifiestos, `Cargo.lock` y el binario
no arrastran Qt/QRhi/cxx.

## Flujo de datos y ciclo de vida

```text
QML fuente -> qml-syntax (AST) -> qml-runtime (objetos/bindings/JS)
  -> kani-runtime (API Quickshell) -> kani-engine::QmlDocument
  -> kani-render (wgpu) -> kani-wayland + kani-session + kani-host
  -> compositor Wayland
```

`kani-sdk::KaniApp` define el ciclo de vida: `Created`, `load()` → `Loaded`,
`start()` → `Running`, `step()`/`pump()`/`run()`, recarga (`Reloading`; si
falla se conserva la generación anterior) y `stop()`/`Drop` → `Stopped`/`Failed`.
Sin `WAYLAND_DISPLAY`, o con `KANI_HEADLESS=1`, el binario ejecuta un smoke
headless determinista; con display abre una ventana layer-shell mediante
`kani-wayland` y `kani-render`.

Los tests son headless y aislados, sin display, audio, compositor, bus de
sesión real ni escrituras fuera de directorios temporales. `sh scripts/test.sh`
ejecuta la suite, el chequeo no-Qt y fixtures QML puros; `scripts/bundle.sh`
genera un bundle reproducible con checksums.

## Niveles de compatibilidad

- **Nivel 0**: API QML, CLI e IPC de Quickshell 0.3.2 (obligatorio).
- **Nivel 1**: lenguaje QML/JS y núcleo QtQuick usado por shells reales
  (obligatorio).
- **Nivel 2**: módulos Qt usados por shells (Controls, Dialogs/Platform,
  GraphicalEffects, Multimedia, Kirigami/Plasma) con el subconjunto de
  adaptadores documentado; WebEngine, UI nativa de plataforma y pipelines Qt
  completos quedan fuera de alcance.

Detalle y límites en [`../COMPATIBILITY.md`](../COMPATIBILITY.md) y
[`COMPATIBILITY.md`](COMPATIBILITY.md).
