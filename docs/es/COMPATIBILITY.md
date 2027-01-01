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

La matriz versionada cubre **145/145 tipos exportados y 1373/1373 miembros** de
Quickshell 0.3.2; el test `api_parity` falla ante cualquier regresión.

## Superficie compatible

- **Core**: `Quickshell`, `ShellRoot` (incluido reload de `source`),
  `ShellScreen` como objetos, `ShellModel`, `Scope`, `Singleton`,
  `LazyLoader`/`Loader`, `Region` (geometría subtract/intersect/xor y
  máscaras), `Variants`, `ProxyWindowBase`, `PersistentProperties`,
  `BoundComponent`, `Retainable`/`RetainableLock`, `TransformWatcher`,
  `EasingCurve`, `ColorQuantizer`, `ObjectModel`, `ScriptModel`, `ElapsedTimer`,
  `SystemClock`, `DesktopEntries`/`QsMenu*` (con `.desktop` reales), `Clipboard`
  y `Greetd`.
- **Ventanas**: `PanelWindow`, `FloatingWindow`, `PopupWindow`, `QsWindow`,
  `XPanelWindow`; proyección a `WindowSpec`/`PopupSpec`, layer-shell, popups con
  positioner/slide/flip/resize/reposition tokens, hotplug de salidas, DPR/escala
  fraccional/viewporter, regiones de entrada y frame callbacks. X11 incluye
  cliente de protocolo core puro (auth/setup, requests/eventos core, subconjunto
  EWMH) y adaptador de sesión headless; RandR/XInput2/GLX no están.
- **IO**: `FileView` con watcher en background, reglas de escritura/atomicidad y
  `JsonAdapter`; `Process` con streaming real stdout/stderr, stdin y
  kill/terminate; `Socket`/`SocketServer`; `IpcHandler` servido por socket Unix
  JSON-lines versionado con cliente `Kani ipc` real (`show/call/prop/wait/listen`);
  `RawLevelSource` con `cava`/comando real y fallback puro.
- **Servicios**: MPRIS, notificaciones con acciones/respuesta inline, UPower/
  PowerProfiles, PipeWire (`pw-dump`/`wpctl`), SystemTray/DBusMenu/QsMenu,
  NetworkManager, BlueZ, Polkit/PAM, Greetd por socket y portapapeles. La
  sincronización D-Bus viva usa polling en background; los tests de bus privado
  se omiten limpiamente sin `dbus-daemon`. Polkit/PAM en runtime son inyectables.
- **Wayland/input/WM**: parseo XKB con fallback US, modificadores, dead
  keys/compose, puntero/táctil/gestos, IME `text-input-v3`/`input-method-v2`,
  portapapeles/DnD; modelos de contrato para session-lock, screencopy,
  idle-inhibit/notify, shortcut-inhibit, background-effect, screen-corner y
  global-shortcuts (los bindings vivos de esas extensiones no están cableados).
  Proveedores Hyprland/Sway-i3/Niri/ext-workspace con tests de sockets Unix y
  modelos Quickshell WindowManager/ToplevelManager.
- **QML/JS**: `MiniJs` cubre template strings con interpolación,
  destructuring/spread/rest, getters/setters, clases/prototipos, excepciones,
  regex, `Set`/`Map`, `JSON`, métodos estándar y coerciones JS. Quedan fuera
  generadores/async, Proxy/Symbol, tagged templates, import dinámico y
  lookbehind/backreferences; QuickJS sigue siendo opcional.
- **Modelos/vistas**: `ListModel`/`ObjectModel`/`ScriptModel`, `Repeater`/
  `Instantiator`, `ListView`/`GridView` con selección, cabeceras/secciones y
  reutilización de delegates; las vistas son modelos headless (sin renderizado
  ni virtualización; `cacheBuffer` no virtualiza).
- **QtQuick/Render/Media**: `TextInput`/`Keys`/foco, estados/transiciones,
  `Canvas` Context2D real, `Shape`/SVG, `MultiEffect` con máscaras/capas,
  `ShaderEffect`/`ShaderEffectSource`, WGSL y traducción GLSL parcial; shaping
  complejo con bidi, fallback multi-fuente, emoji de color, rich text básico,
  `FontLoader`/`FontMetrics`, SVG/iconos, GIF/APNG; `MediaPlayer`/`VideoOutput`/
  `VideoFrameRelay` reales con FFmpeg persistente, YUV420P/NV12 software y
  pacing; audio no se decodifica y no hay DMA-BUF hardware.
- **Adaptadores Qt (subconjunto documentado)**: Controls, Dialogs/Platform,
  GraphicalEffects, Multimedia, Kirigami/Plasma de Kabuto/Plasma/Neon cargan y
  se comportan headless; efectos avanzados sin equivalente emiten diagnósticos
  explícitos.

## No soportado explícitamente

WebEngine; motor de estilos completo de QtQuick.Controls; diálogos nativos de
plataforma; cámara/entrada-salida de audio; decodificación hardware; SVG/CSS
completo; comportamiento de presentación exclusivo de Qt (plugins de plataforma,
caché QV4, variables `QT_*`/`QSG_*`, `qt.conf`, jemalloc, crash handler).

## CLI e IPC

`Kani` implementa `--version`, `--help`, `-p/-c/-m`, `-n/-d`, flags de log,
`check`, `launch`, `list`, `kill`, `ipc`, `log`, `errors`, `memory`, `frames` y
`ui` con datos vivos. `frames start FILE` aún no escribe logs por frame y
`listen` se desconecta al recargar. `KANI_ENGINE=qt` avisa y usa el motor Rust.

Verificación: `cargo test --workspace`, `sh scripts/test.sh`,
`sh scripts/bench.sh` y `sh scripts/check-no-qt.sh`.
