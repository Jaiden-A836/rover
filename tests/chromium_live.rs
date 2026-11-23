#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Launches an installed Chromium-family browser when one is present.

use rover::browser::discovery::first_chromium;
use rover::browser::factory::probe;

#[tokio::test]
async fn chromium_family_opens_a_local_page() {
    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let summary = probe(&browser)
        .await
        .unwrap_or_else(|err| panic!("{} failed: {err}", browser.name));
    assert!(
        summary.contains("Rover Test"),
        "expected the test title in {summary}"
    );
}

#[tokio::test]
async fn rover_paints_a_page_from_browser_layout() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::paint::{BandRequest, paint_band};
    use rover::render::scene::Scene;
    use std::collections::HashMap;
    use std::sync::Arc;

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let profile = std::env::temp_dir().join(format!("rover-scene-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
    };
    let html = r#"<!DOCTYPE html><html><body style="margin:0;font-family:sans-serif">
      <div style="background:#e63946;height:80px;color:#fff;padding:20px;font-size:32px">Rover Banner</div>
      <div style="background:linear-gradient(#1d3557,#457b9d);height:60px;margin:10px;border-radius:12px"></div>
      <p style="margin:20px">Paragraph text with a <a href="https://example.com/next">link</a>.</p>
      <button style="margin:20px;padding:8px 16px">Press</button></body></html>"#;
    let url = std::env::var("ROVER_SCENE_URL")
        .unwrap_or_else(|_| format!("data:text/html,{}", urlencoding::encode(html)));
    let mut launched = launch(&browser, request).await.expect("launch");
    let tab = launched.adapter.create_tab(Some(&url)).await.expect("tab");
    let text = launched
        .adapter
        .page_scene(&tab.target_id, 900, 700)
        .await
        .expect("scene");
    let scene = Scene::parse(&text).expect("parse");
    let mut images = HashMap::new();
    for (id, src) in scene.image_sources().into_iter().take(20) {
        if let Ok(bytes) = launched.adapter.read_image(&tab.target_id, &id, &src).await {
            if let Ok(image) = rover::media::decode(&bytes) {
                images.insert(src, Arc::new(image));
            }
        }
    }
    eprintln!("images loaded: {}", images.len());
    let _ = launched.adapter.disconnect().await;
    if std::env::var("ROVER_SCENE_URL").is_err() {
        assert!(
            scene
                .hits
                .iter()
                .any(|hit| hit.href.as_deref() == Some("https://example.com/next"))
        );
    }
    let band = paint_band(&BandRequest {
        scene: Arc::new(scene),
        images,
        top: 0.0,
        height: 700.0,
        scale: 1.0,
    })
    .expect("paint");
    let rgba = band.image.to_rgba8();
    if std::env::var("ROVER_SCENE_URL").is_err() {
        let banner = rgba.get_pixel(600, 40).0;
        assert!(banner[0] > 200 && banner[1] < 90, "banner pixel {banner:?}");
    }
    if let Ok(dir) = std::env::var("ROVER_SHOT_DIR") {
        let _ = band
            .image
            .save(std::path::Path::new(&dir).join("scene.png"));
    }
}
