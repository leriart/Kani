# Compatibilidad

Resumen en español; la versión inglesa de referencia es
[`../COMPATIBILITY.md`](../COMPATIBILITY.md).

Kani implementa la API de **Quickshell 0.3.2** y el núcleo **QML/QtQuick** que
usan las shells reales (referencia: Kabuto Shell), en tres niveles:

| Nivel | Alcance | Compromiso |
| --- | --- | --- |
| **0** | API QML, tipos, objetos adjuntos, CLI e IPC de Quickshell 0.3.2 | Obligatorio |
| **1** | Lenguaje QML/JavaScript y núcleo QtQuick | Obligatorio |
| **2** | Módulos opcionales de Qt (Controls, Dialogs, Platform, GraphicalEffects, Kirigami/Plasma, QtMultimedia completo, WebEngine) | Fuera de alcance; solo adaptadores documentados |

## Superficie compatible

- **Core**: singleton `Quickshell` (`screens`, `clipboardText`, `env`,
  `hasVersion`, `execDetached`, `iconPath`, rutas y recarga), `ShellRoot`,
  `ShellScreen`, `Variants`, `Scope`, `Singleton`, `LazyLoader`, `Loader`,
  `Region`, `PanelAnchors`/`PanelMargins`, `ProxyWindowBase`.
  `PersistentProperties`, `BoundComponent`, `Retainable`/`RetainableLock`,
  `TransformWatcher`, `EasingCurve`, `ColorQuantizer`, `ObjectModel`,
  `ScriptModel`, `ListView` y `GridView` tienen semántica headless real
  (persistencia por `reloadableId`, componentes enlazados con propagación de
  valores, señales de ciclo de vida de retainables, cuantización median-cut
  sobre PPM/PAM/PNG y reutilización de delegates). `QsMenu*` y
  `DesktopEntries` siguen siendo modelos de metadatos; las vistas no tienen
  renderizado ni virtualización todavía (`cacheBuffer` se expone, pero todos
  los delegates se instancian).
- **Ventanas**: `PanelWindow`, `FloatingWindow`, `PopupWindow`,
  `WlrLayershell` y adjuntos; los objetos QML son modelos nativos que se
  proyectan a `WindowSpec`/`PopupSpec` y los crea la capa Wayland. Quedan
  parciales detalles finos de popups y propiedades vivas de `QsWindow`.
- **IO**: `FileView`/`JsonAdapter`, `Process`, `StdioCollector`, `SplitParser`,
  `Socket`/`SocketServer`, `IpcHandler`, `RawLevelSource`. En el runtime
  headless los procesos son dry-run por defecto, los archivos pueden ser
  virtuales y no hay hilo de vigilancia ni transporte `Kani ipc` conectado.
- **Servicios**: MPRIS, notificaciones, UPower/PowerProfiles, PipeWire,
  bandeja/DBusMenu, Bluetooth, NetworkManager, Polkit/PAM y portapapeles tienen
  modelos puros y adaptadores D-Bus/zbus en crates separados
  (`kani-dbus-services`, `kani-dbus-extra`, `kani-system-services`); algunos
  como PipeWire o Greetd aún no tienen cliente real conectado. `Quickshell.Wayland`
  expone tipos y la capa `kani-wayland` implementa layer-shell/xdg-shell/popups,
  DPR, outputs y máscaras; faltan XKB/IME/touch, sesión-lock real, screencopy y
  Hyprland/I3 vivos. `Quickshell.WindowManager` está en `kani-wm`. La caché
  persistente de AST QML y el `Loader` asíncrono con time-slicing están en
  `qml-runtime`; el registro `IpcHandler` en proceso es seguro frente a fugas.
- **QtQuick**: ítems base, layouts, texto, `TextInput` (edición, selección,
  echo modes, validadores, inputMask, foco y `Keys`), `State`/
  `PropertyChanges`/`Transition`, animaciones, `Shape`/`MultiEffect`/shaders
  WGSL, imágenes y frames de vídeo. `MiniJs` es el evaluador por defecto e
  implementa template strings, destructuring/spread/rest, getters/setters,
  clases/prototipos, excepciones, regex, `Set`/`Map`, `JSON`, métodos estándar
  y coerciones JS (quedan fuera generadores/async, Proxy/Symbol, tagged
  templates, import dinámico y backreferences/lookbehind de regex); QuickJS
  completo sigue siendo opcional (feature `quickjs`). `ListModel`/`ObjectModel`/
  `ScriptModel`, `Repeater`/`Instantiator` y `ListView`/`GridView` (cabeceras,
  secciones y reutilización de delegates) tienen modelo headless funcional.
  Texto usa una fuente por nodo sin fallback complejo/bidi; no hay
  `MultiEffect` masking ni shaders GLSL/QSB; `Canvas` existe en `kani-canvas`
  pero el runtime QML lo registra como placeholder; multimedia no tiene
  decodificación hardware.

## No soportado explícitamente

`QtQuick.Controls`, `QtQuick.Dialogs`, `Qt.labs.platform`,
`Qt5Compat.GraphicalEffects`, Kirigami/Plasma, `QtMultimedia` completo,
WebEngine y comportamiento de presentación exclusivo de Qt (plugins de
plataforma, formato de caché QV4 de Qt, variables `QT_*`/`QSG_*`, `qt.conf`,
jemalloc auto-reclaim, crash handler de Qt). Los pragmas `//@` y variables legacy se
aceptan por compatibilidad y se ignoran si solo afectan a Qt.

## CLI e IPC

El binario `Kani` implementa `--version`, `--help`, `-p/-c/-m`,
`-n/--daemonize`, flags de log, `check`, `launch`, `list`, `kill`, cliente
`ipc`, `log` y `errors`. `memory`, `frames` y `ui` son stubs explicativos y el
transporte `IpcHandler` aún no está conectado (`call`/`prop`/`wait`/`listen`
devuelven error claro). `KANI_ENGINE=qt` avisa y usa el motor Rust.

Verificación: `cargo test --workspace`, `sh scripts/test.sh` (fixtures
`tests/pure/*.qml`) y `sh scripts/check-no-qt.sh`.
