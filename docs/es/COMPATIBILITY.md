# Compatibilidad

Resumen en español; la versión inglesa de referencia es
[`../COMPATIBILITY.md`](../COMPATIBILITY.md).

Kani implementa la API de **Quickshell 0.3.2** y el núcleo **QML/QtQuick** que
usan las shells reales (referencia: Kabuto Shell), en tres niveles:

| Nivel | Alcance | Compromiso |
| --- | --- | --- |
| **0** | API QML, tipos, objetos adjuntos, CLI e IPC de Quickshell 0.3.2 | Obligatorio |
| **1** | Lenguaje QML/JavaScript y núcleo QtQuick | Obligatorio |
| **2** | Módulos Qt usados por shells (Controls, Dialogs, GraphicalEffects, Multimedia, Kirigami/Plasma) | Adaptadores para el subconjunto documentado; Qt completo/WebEngine fuera de alcance |

La matriz versionada schema v2 cubre **30 módulos, 157 tipos exportados (149
C++ + 8 QML), 672 propiedades, 554 señales, 304 métodos/sobrecargas, 35 enums y
224 valores**, con tipos/flags readonly/list, parámetros, valores de retorno,
enums, prototipos/herencia y revisiones; incluye tipos exportados por `qmldir`
como `ClippingWrapperRectangleInternal`. El test `api_parity` valida el
contrato de runtime contra la matriz y clasifica toda la superficie (157 tipos
de matriz + extras documentados + adaptadores Qt).

## Superficie compatible

- **Core**: `Quickshell`, `ShellRoot` (incluido reload de `source`),
  `ShellScreen` como objetos, `ShellModel`, `Scope`, `Singleton`,
  `LazyLoader`/`Loader`, `Region` (geometría subtract/intersect/xor y
  máscaras), `Variants`, `ProxyWindowBase`, `PersistentProperties`,
  `BoundComponent`, `Retainable`/`RetainableLock`, `TransformWatcher`,
  `EasingCurve`, `ColorQuantizer`, `ObjectModel`, `ScriptModel`, `ElapsedTimer`,
  `SystemClock`, `DesktopEntries`/`QsMenu*` (con `.desktop` reales), `Clipboard`
  y `Greetd`. El ciclo de reload es transaccional: `Quickshell.reload()` y
  `watchFiles` recargan de verdad, conservan estado/IPC/servicios, emiten
  `reloadCompleted`/`reloadFailed` y `inhibitReloadPopup`/`_retire`/`GC` tienen
  efecto.
- **Ventanas**: `PanelWindow`, `FloatingWindow`, `PopupWindow`, `QsWindow`,
  `XPanelWindow`; proyección a `WindowSpec`/`PopupSpec`, layer-shell, popups con
  positioner/slide/flip/resize/reposition tokens, hotplug de salidas, DPR/escala
  fraccional/viewporter, regiones de entrada y frame callbacks. X11 incluye
  cliente puro core/EWMH + `QueryExtension`, RandR 1.2–1.4 básico y XInput2 raw;
  el host productivo conecta automáticamente si hay `DISPLAY` (`KANI_X11*`/
  `KANI_HEADLESS`), actualiza `X11Connection`/`X11Window` y enruta entrada.
  Límites: sin XKB completo (fallback US), sin XRender/GLX/Composite ni
  valuadores absolutos XI2.
- **IO**: `FileView` con watcher en background y reglas de escritura/atomicidad;
  `Process` con streaming real stdout/stderr, stdin y kill/terminate; `Socket`
  real Unix/TCP con hilos de lectura/escritura, reconexión y limpieza;
  `SocketServer` Unix concurrente con handler `Component`; `DataStream`/
  `SplitParser`/`StdioCollector` alimentados por bytes reales; `IpcHandler` por
  socket Unix JSON-lines versionado con `Kani ipc` real (`show/call/prop/wait/
  listen`, re-suscripción automática tras reload); `RawLevelSource` con
  `cava`/comando real y fallback puro.
- **Servicios**: MPRIS, notificaciones con daemon real y acciones/respuesta
  inline, UPower/PowerProfiles, PipeWire (`pw-dump`/`wpctl`), SystemTray/
  DBusMenu/QsMenu, NetworkManager, BlueZ, Polkit/PAM con helper PAM y agente
  polkit D-Bus vivos (con fallback inyectable), Greetd por socket y
  portapapeles. Producción autodetecta buses de sesión/sistema, usa workers
  separados con suscripciones de señales D-Bus + polling acotado, reconexión y
  apagado limpio; `RuntimeConfig::isolated()` sigue offline.
- **Wayland/input/WM**: bindings vivos de compositor/shm/seat/output,
  layer-shell, xdg-shell/popups, fractional scale/viewporter, XKB, puntero/
  táctil/rueda/teclado, `wl_data_device` (portapapeles/primary/DnD),
  `zwp_text_input_v3`, session-lock, `wlr-screencopy`/`ext-image-copy`,
  idle-inhibit/notify, shortcut-inhibit, background-effect y ext-workspace.
  La entrada Wayland/X11 se enruta con hit-testing a `MouseArea`, handlers,
  `Flickable`/vistas, `Shortcut`, `TextInput`/foco y Controls. `Hyprland`/`I3`
  usan sockets vivos con eventos y dispatch; `WindowManager`/`ToplevelManager`
  se pueblan en vivo. Límites: `zwp_input_method_v2` y global-shortcuts sin
  protocolo en las crates disponibles (estado/modelo), captura ext-image-copy
  limitada a outputs, foco de popups/multitouch/gestos simplificados; Niri queda
  en `kani-wm` sin worker QML.
- **QML/JS**: `MiniJs` cubre template strings, tagged templates, destructuring/
  spread/rest, getters/setters, clases/prototipos, excepciones, generadores
  (`function*`/`yield`/`yield*`), `async`/`await` con Promises síncronas, regex
  con backreferences/grupos con nombre/lookaround, `Date` local con TZ, Map/Set
  con orden/identidad, `Object.freeze`/`seal`/`preventExtensions` aplicados,
  `JSON`, métodos estándar y coerciones. `Proxy`/`Symbol`/import dinámico
  devuelven error explícito; generadores sin reanudación con valores enviados y
  Promises síncronas; QuickJS sigue opcional.
- **Modelos/vistas**: `ListModel`/`ObjectModel`/`ScriptModel`, `Repeater`/
  `Instantiator`, `ListView`/`GridView`/`Flickable` con scroll, clipping,
  virtualización/culling en bridge, arrastre/rueda/inercia básica; QML aún
  instancia todos los delegates (sin pool de reciclado).
- **QtQuick/Render/Media**: `TextInput`/`Keys`/foco, estados/transiciones,
  `Canvas` Context2D con raster tiny-skia real (clipping, `clearRect` parcial,
  composición/blends, gradientes/patrones, antialias), `Shape`/SVG (gradientes,
  transformaciones, CSS, clip, texto; filtros no soportados con diagnóstico),
  Widgets/Controls con render headless y clipping/iconos, `MultiEffect` con
  bounds/padding/caché, `ShaderEffect`/`ShaderEffectSource` con captura y
  texturas reales, WGSL/GLSL parcial, shaping complejo con bidi (paréntesis/
  isolates), rich text inline CSS, atlas de glifos incremental, `FontLoader`
  propagado al renderer; `MediaPlayer`/`VideoOutput`/`VideoFrameRelay` reales
  con FFmpeg persistente y audio software PCM (WAV/raw/FFmpeg) con sinks
  deterministas; `AudioInput` no soportado y el runtime aislado no lanza
  reproducción real; sin DMA-BUF hardware.
- **Adaptadores Qt (subconjunto documentado)**: Controls, Dialogs/Platform,
  GraphicalEffects (más efectos avanzados reales; `HueSaturation` hue/
  lightness, `ConicalGradient`, `DropShadow.spread` y algunos kernels quedan
  aproximados con diagnóstico), Multimedia, Kirigami/Plasma de Kabuto/Plasma/
  Neon cargan y se comportan headless.

## No soportado explícitamente

WebEngine; motor de estilos completo de QtQuick.Controls; diálogos nativos de
plataforma; cámara y enrutado hardware/persistente de audio; decodificación
hardware; SVG/CSS/filtros completos; Proxy/Symbol/import dinámico; debugger QML
completo; purga de arena jemalloc; comportamiento de presentación exclusivo de
Qt (plugins de plataforma, caché QV4, variables `QT_*`/`QSG_*`, `qt.conf`,
crash handler).

## CLI e IPC

`Kani` implementa `--version`, `--help`, `-p/-c/-m`, `-n/-d`, flags de log,
`check`, `launch`, `list`, `kill`, `ipc`, `log`, `errors`, `memory`, `frames` y
`ui` con datos vivos. `frames start FILE` escribe logs JSONL por frame reales
(truncado al iniciar, flush por frame, stop/status y preservación en reload);
`listen` se re-suscribe/reconecta automáticamente al cambiar la generación tras
reload; `memory reclaim` ejecuta una pasada determinista real y reporta
estadísticas antes/después. `KANI_ENGINE=qt` avisa y usa el motor Rust.

Verificación: `cargo test --workspace`, `sh scripts/test.sh`,
`sh scripts/bench.sh` y `sh scripts/check-no-qt.sh`; los tests usan sockets
privados y se omiten limpiamente sin display/audio/compositor/bus. La E2E viva
con compositor y mediciones nuevas de CPU/RSS requieren un compositor/display
real no disponible en este entorno.
