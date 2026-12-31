use kani_conformance::scene::{
    CapturedFrame, ImageTolerance, SCENE_SCHEMA_VERSION, SceneExpectation, SceneManifest,
    SceneScenario, ScreenshotExpectation, Viewport, diff_frames,
};

fn sample_scenario(id: &str) -> SceneScenario {
    SceneScenario {
        id: id.to_string(),
        description: "bar at the top edge".to_string(),
        qml: "tests/visual/Bar.qml".to_string(),
        viewport: Viewport {
            width: 1280,
            height: 720,
            scale_milli: 1000,
        },
        settle_ticks: 3,
        env: Default::default(),
        screenshot: ScreenshotExpectation {
            reference: "references/bar.png".to_string(),
            width: 1280,
            height: 720,
            tolerance: ImageTolerance::default(),
        },
        scene: SceneExpectation {
            root_type: Some("Item".to_string()),
            min_nodes: Some(1),
            required_text: vec!["12:00".to_string()],
        },
    }
}

#[test]
fn manifest_roundtrips_and_validates() {
    let manifest = SceneManifest {
        schema_version: SCENE_SCHEMA_VERSION,
        scenarios: vec![sample_scenario("bar")],
    };
    assert!(manifest.validate().is_empty(), "{:?}", manifest.validate());
    let json = manifest.to_json();
    let parsed = SceneManifest::from_json(&json).expect("manifest JSON");
    assert_eq!(manifest, parsed);
}

#[test]
fn manifest_reports_invalid_scenarios() {
    let mut first = sample_scenario("dup");
    first.screenshot.reference = "../outside.png".to_string();
    first.viewport.width = 0;
    let manifest = SceneManifest {
        schema_version: SCENE_SCHEMA_VERSION,
        scenarios: vec![first, sample_scenario("dup")],
    };
    let problems = manifest.validate();
    assert!(problems.iter().any(|p| p.contains("duplicate scenario id")));
    assert!(problems.iter().any(|p| p.contains("must be relative")));
    assert!(problems.iter().any(|p| p.contains("invalid viewport")));
}

#[test]
fn viewport_pixel_size_applies_scale() {
    let viewport = Viewport {
        width: 100,
        height: 50,
        scale_milli: 1500,
    };
    assert_eq!(viewport.pixels(), Some((150, 75)));
    assert_eq!(
        Viewport {
            width: 0,
            height: 50,
            scale_milli: 1000
        }
        .pixels(),
        None
    );
}

#[test]
fn frame_diff_applies_channel_and_pixel_tolerance() {
    let expected = CapturedFrame::new(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 255]).unwrap();
    let close = CapturedFrame::new(2, 1, vec![11, 20, 30, 255, 40, 50, 61, 255]).unwrap();
    let tolerance = ImageTolerance {
        max_channel_delta: 2,
        max_changed_pixels_ppm: 0,
    };
    let diff = diff_frames(&expected, &close, &tolerance).unwrap();
    assert_eq!(diff.changed_pixels, 0);
    assert_eq!(diff.max_channel_delta, 1);
    assert!(diff.within(&tolerance));

    let far = CapturedFrame::new(2, 1, vec![200, 20, 30, 255, 40, 50, 60, 255]).unwrap();
    let diff = diff_frames(&expected, &far, &tolerance).unwrap();
    assert_eq!(diff.changed_pixels, 1);
    assert_eq!(diff.changed_pixels_ppm, 500_000);
    assert!(!diff.within(&tolerance));
}

#[test]
fn frame_diff_rejects_size_mismatch_and_bad_buffers() {
    let a = CapturedFrame::new(1, 1, vec![0; 4]).unwrap();
    let b = CapturedFrame::new(2, 1, vec![0; 8]).unwrap();
    assert!(diff_frames(&a, &b, &ImageTolerance::default()).is_err());
    assert!(CapturedFrame::new(1, 1, vec![0; 3]).is_err());
    assert!(CapturedFrame::new(0, 1, vec![]).is_err());
}
