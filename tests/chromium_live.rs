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

/// Serve a long page with many images from loopback, then check what the
/// browser reports to Rover: every image (also lazy ones), shadows, same-origin
/// iframes, and the change counter after JavaScript edits the page.
#[tokio::test]
async fn scene_covers_many_lazy_images_shadows_iframes_and_dynamic_changes() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::scene::{Item, Scene};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let count = 60usize;
    let mut page = String::from(
        "<!DOCTYPE html><html><body style='margin:0;font-family:sans-serif'>\
         <div id=card style='margin:20px;padding:10px;width:200px;box-shadow:0 4px 12px rgba(0,0,0,.4);background:#fff'>Card</div>\
         <iframe srcdoc=\"<body style='margin:0'><p>IFRAME TEXT</p></body>\" style='border:0;width:300px;height:60px'></iframe>\
         <div id=dyn>before</div>\
         <script>setTimeout(function(){document.getElementById('dyn').textContent='after the script ran';},700)</script>",
    );
    for index in 0..count {
        let sizes = [(40, 30), (200, 120), (90, 90), (320, 80)];
        let lazy = if index % 2 == 0 { " loading=lazy" } else { "" };
        page.push_str(&format!(
            "<div style='height:300px'><img{lazy} src='/i/{index}.png?w={}&h={}' width={} height={}></div>",
            sizes[index % 4].0,
            sizes[index % 4].1,
            sizes[index % 4].0,
            sizes[index % 4].1,
        ));
    }
    page.push_str("</body></html>");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let page = page.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 4096];
                let n = stream.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (kind, body): (&str, Vec<u8>) = if path.starts_with("/i/") {
                    let query = path.split('?').nth(1).unwrap_or("");
                    let get = |key: &str| {
                        query
                            .split('&')
                            .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
                            .and_then(|value| value.parse::<u32>().ok())
                            .unwrap_or(10)
                    };
                    let image = image::RgbaImage::from_pixel(
                        get("w"),
                        get("h"),
                        image::Rgba([30, 144, 255, 255]),
                    );
                    let mut bytes = Vec::new();
                    image
                        .write_with_encoder(image::codecs::png::PngEncoder::new(&mut bytes))
                        .expect("png");
                    ("image/png", bytes)
                } else {
                    ("text/html", page.into_bytes())
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });

    let profile = std::env::temp_dir().join(format!("rover-scene-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
    };
    let mut launched = launch(&browser, request).await.expect("launch");
    let url = format!("http://127.0.0.1:{port}/");
    let tab = launched.adapter.create_tab(Some(&url)).await.expect("tab");
    let target = tab.target_id;

    let first = launched.adapter.page_probe(&target).await.expect("probe");
    assert!(
        first.contains("\"on\":false"),
        "observer starts with the first scene: {first}"
    );
    let text = launched
        .adapter
        .page_scene(&target, 900, 700)
        .await
        .expect("scene");
    let scene = Scene::parse(&text).expect("parse");
    let images = scene
        .items
        .iter()
        .filter(|item| matches!(item, Item::Image { .. }))
        .count();
    assert!(
        images >= count,
        "all {count} images reach the scene, got {images}"
    );
    assert!(
        scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Box { sh, .. } if !sh.is_empty())),
        "box-shadow is reported"
    );
    assert!(
        scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Text { s, .. } if s.contains("IFRAME"))),
        "iframe text is reported"
    );

    // Lazy images far down load once the scene asked for eager loading.
    let mut loaded = 0;
    for (id, src) in scene.image_sources() {
        for _ in 0..8 {
            match launched.adapter.read_image(&target, &id, &src).await {
                Ok(bytes) if rover::media::decode(&bytes).is_ok() => {
                    loaded += 1;
                    break;
                }
                _ => tokio::time::sleep(std::time::Duration::from_millis(250)).await,
            }
        }
    }
    assert!(loaded >= count - 2, "loaded {loaded} of {count} images");

    // The page changes itself; the counter moves and the next scene differs.
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let probe = launched.adapter.page_probe(&target).await.expect("probe");
    let value: serde_json::Value = serde_json::from_str(&probe).expect("json");
    assert!(
        value["rev"].as_u64().unwrap_or(0) > scene.rev,
        "probe: {probe}"
    );
    let again = Scene::parse(
        &launched
            .adapter
            .page_scene(&target, 900, 700)
            .await
            .expect("scene"),
    )
    .expect("parse");
    assert!(
        again
            .items
            .iter()
            .any(|item| matches!(item, Item::Text { s, .. } if s.contains("after"))),
        "script-driven text reaches the scene"
    );
    let _ = launched.adapter.disconnect().await;
}
