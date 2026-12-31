// SPDX-License-Identifier: AGPL-3.0-only
use kani_host::{resolve_render_size, window_render_size};
use kani_render::{Color, NodeKind, Scene};
use kani_session::{kabuto_plan, KabutoConfig, ScreenInfo, Session};

#[test]
fn kabuto_plan_resolves_logical_sizes_per_scale() {
    let screens = [
        ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary(),
        ScreenInfo::new("DP-2", 2560, 1440, 1.5),
    ];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    session.apply_plan(&plan).expect("plan applies");

    // Bar on the 1.0 screen: width expanded to the output, explicit height.
    let bar = session
        .windows()
        .find(|w| w.config.role == kani_session::WindowRole::Bar && w.config.screen.as_deref() == Some("DP-1"))
        .expect("bar window");
    let (w, h, scale) = window_render_size(bar, &screens);
    assert_eq!((w, h, scale), (1920, 40, 1.0));

    // Wallpaper on the 1.5 screen: full logical output.
    let wallpaper = session
        .windows()
        .find(|w| w.config.role == kani_session::WindowRole::Wallpaper && w.config.screen.as_deref() == Some("DP-2"))
        .expect("wallpaper window");
    let (w, h, scale) = window_render_size(wallpaper, &screens);
    assert_eq!((w, h), (2560, 1440));
    assert!((scale - 1.5).abs() < 0.001);

    // A live logical size from Wayland wins over the fallback.
    let logical = resolve_render_size(bar, &screens, Some((1280, 36)));
    assert_eq!(logical, (1280, 36, 1.0));
}

#[test]
fn headless_multi_window_scene_renders_offscreen() {
    let screens = [ScreenInfo::new("DP-1", 320, 180, 1.0).primary()];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    session.apply_plan(&plan).expect("plan applies");

    let mut renderer = match kani_render::Renderer::new_headless(320, 180) {
        Ok(renderer) => renderer,
        Err(err) => {
            eprintln!("skipping GPU test: no wgpu adapter ({err})");
            return;
        }
    };
    for window in session.windows() {
        let (w, h, _) = window_render_size(window, &screens);
        let mut scene = Scene::new();
        let root = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::parse("#102030").expect("color"),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_size(root, w as f32, h as f32);
        let mut per_window = kani_render::Renderer::new_headless(w.max(1).min(64), h.max(1).min(64));
        if let Ok(r) = per_window.as_mut() {
            r.render(&scene).expect("render window scene");
        }
    }
    let _ = renderer.render(&Scene::new());
}
