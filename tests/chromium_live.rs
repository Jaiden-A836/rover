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

/// Stacking contexts, masks, text and inset shadows, and background sprites as
/// the browser reports them.
#[tokio::test]
async fn scene_orders_stacking_contexts_and_reports_masks_and_shadows() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::scene::{Item, Scene};

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    // The child has z-index 9999 but lives inside a context with z-index 1, so
    // the later sibling with z-index 2 must paint above it.
    let html = r#"<!DOCTYPE html><html><body style="margin:0">
      <div style="position:relative;z-index:1;width:100px;height:100px;background:rgb(1,1,1)">
        <div style="position:absolute;z-index:9999;width:50px;height:50px;background:rgb(2,2,2)"></div>
      </div>
      <div style="position:absolute;top:0;left:0;z-index:2;width:30px;height:30px;background:rgb(3,3,3)"></div>
      <p style="text-shadow:2px 2px 4px rgb(9,8,7);color:#000">shadowed</p>
      <div style="width:60px;height:30px;box-shadow:inset 0 0 8px rgb(5,5,5)"></div>
      <div style="width:24px;height:24px;background:red;-webkit-mask-image:url(data:image/svg+xml;utf8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20width%3D%2210%22%20height%3D%2210%22%3E%3Ccircle%20cx%3D%225%22%20cy%3D%225%22%20r%3D%225%22%2F%3E%3C%2Fsvg%3E);-webkit-mask-size:contain"></div>
      <div style="width:40px;height:20px;background:url(data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7) -10px 0 no-repeat"></div>
    </body></html>"#;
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
    let url = format!("data:text/html,{}", urlencoding::encode(html));
    let tab = launched.adapter.create_tab(Some(&url)).await.expect("tab");
    let text = launched
        .adapter
        .page_scene(&tab.target_id, 600, 600)
        .await
        .expect("scene");
    let _ = launched.adapter.disconnect().await;
    let scene = Scene::parse(&text).expect("parse");

    let index_of = |wanted: [u8; 3]| {
        scene
            .items
            .iter()
            .position(|item| matches!(item, Item::Box { bg: Some(bg), .. } if bg[..3] == wanted))
    };
    let parent = index_of([1, 1, 1]).expect("parent box");
    let child = index_of([2, 2, 2]).expect("child box");
    let sibling = index_of([3, 3, 3]).expect("sibling box");
    assert!(parent < child, "a context paints its own background first");
    assert!(
        child < sibling,
        "z-index inside a context never beats a later context with a higher z-index"
    );
    assert!(
        scene.items.iter().any(
            |item| matches!(item, Item::Text { sh, .. } if sh.iter().any(|s| s.c[..3] == [9, 8, 7]))
        ),
        "text shadow is reported"
    );
    assert!(
        scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Box { ins, .. } if !ins.is_empty())),
        "inset shadow is reported"
    );
    assert!(
        scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Image { tint: Some(c), .. } if c[0] > 200)),
        "mask image is reported with the element's color"
    );
    assert!(
        scene.items.iter().any(|item| matches!(
            item,
            Item::Image { pos: Some([(x, false), _]), .. } if (*x + 10.0).abs() < 0.1
        )),
        "background position is reported"
    );
}

/// A frame from another site is read from its own browser target and placed
/// into the page's scene.
#[tokio::test]
async fn cross_origin_frames_are_embedded_in_the_scene() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::scene::{Item, Scene};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 4096];
                let n = stream.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let body = if path.starts_with("/inner") {
                    "<body style='margin:0;background:rgb(7,8,9)'><p style='color:#fff;margin:8px'>INNER FRAME TEXT</p></body>"
                        .to_string()
                } else {
                    format!(
                        "<body style='margin:0'><p>outer</p><iframe src='http://localhost:{port}/inner' style='border:0;width:300px;height:120px'></iframe></body>"
                    )
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(body.as_bytes()).await;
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
    let tab = launched
        .adapter
        .create_tab(Some(&format!("http://127.0.0.1:{port}/")))
        .await
        .expect("tab");
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let text = launched
        .adapter
        .page_scene(&tab.target_id, 800, 600)
        .await
        .expect("scene");
    let mut scene = Scene::parse(&text).expect("parse");
    let frames = scene.frames();
    assert_eq!(frames.len(), 1, "the other-site frame is reported");
    let mut loaded = std::collections::HashMap::new();
    for (index, src, _, _) in frames {
        // The frame may still be loading; ask again for a few seconds.
        for _ in 0..40 {
            let inner = launched
                .adapter
                .frame_scene(&tab.target_id, &src)
                .await
                .ok()
                .flatten()
                .and_then(|text| Scene::parse(&text).ok());
            if let Some(inner) = inner {
                if inner
                    .items
                    .iter()
                    .any(|item| matches!(item, Item::Text { s, .. } if s.contains("INNER")))
                {
                    loaded.insert(index, inner);
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
        assert!(loaded.contains_key(&index), "the frame target was read");
    }
    let _ = launched.adapter.disconnect().await;
    scene.embed_frames(loaded);
    assert!(
        scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Text { s, rect, .. } if s.contains("INNER") && rect.y < 140.0)),
        "the frame's text sits inside the page"
    );
    let boxes: Vec<_> = scene
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Box { bg, rect, .. } => Some((*bg, rect.w)),
            _ => None,
        })
        .collect();
    assert!(
        scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Box { bg: Some(bg), .. } if bg[..3] == [7, 8, 9])),
        "frame background missing; boxes: {boxes:?}"
    );
    assert!(scene.frames().is_empty());
}
