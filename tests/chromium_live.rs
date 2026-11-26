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
        mute_audio: true,
        protected_video: false,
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
        fonts: None,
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
        mute_audio: true,
        protected_video: false,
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
    // A long page is read around the view, so walk down it and gather what
    // each part reports.
    assert!(scene.win.is_some(), "a long page is read in parts");
    let mut sources: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut step = 0.0f32;
    let mut current = scene.clone();
    loop {
        for (id, src) in current.image_sources() {
            sources.insert(src, id);
        }
        step += 2500.0;
        if step >= scene.height {
            break;
        }
        let _ = launched
            .adapter
            .page_script(&target, &format!("window.scrollTo(0,{step});\"1\""), false)
            .await;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        current = Scene::parse(
            &launched
                .adapter
                .page_scene(&target, 900, 700)
                .await
                .expect("scene"),
        )
        .expect("parse");
    }
    let _ = launched
        .adapter
        .page_script(&target, "window.scrollTo(0,0);\"1\"", false)
        .await;
    assert!(
        sources.len() >= count,
        "all {count} images reach the scene, got {}",
        sources.len()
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
    for (src, id) in sources.iter().map(|(src, id)| (src.clone(), id.clone())) {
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
        mute_audio: true,
        protected_video: false,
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
        mute_audio: true,
        protected_video: false,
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

/// Paints real websites to PNG files for inspection. Run by hand:
/// `ROVER_SITES="https://example.com https://news.ycombinator.com" ROVER_OUT=/tmp/out \
///  cargo test --test chromium_live render_sites -- --ignored --nocapture`
#[tokio::test]
#[ignore = "needs network access; set ROVER_SITES"]
async fn render_sites() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::paint::{BandRequest, paint_band};
    use rover::render::scene::{Item, Scene};
    use std::collections::HashMap;
    use std::sync::Arc;

    let Ok(sites) = std::env::var("ROVER_SITES") else {
        return;
    };
    let out = std::path::PathBuf::from(std::env::var("ROVER_OUT").unwrap_or_else(|_| ".".into()));
    let _ = std::fs::create_dir_all(&out);
    let height: f32 = std::env::var("ROVER_HEIGHT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1400.0);
    let Some(browser) = first_chromium() else {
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
        mute_audio: true,
        protected_video: false,
    };
    let mut launched = launch(&browser, request).await.expect("launch");
    for (n, site) in sites.split_whitespace().enumerate() {
        let tab = launched.adapter.create_tab(Some(site)).await.expect("tab");
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        let started = std::time::Instant::now();
        let text = launched
            .adapter
            .page_scene(&tab.target_id, 1100, 800)
            .await
            .expect("scene");
        let read = started.elapsed();
        let mut scene = Scene::parse(&text).expect("parse");
        let mut loaded = HashMap::new();
        for (index, src, _, _) in scene.frames() {
            if let Ok(Some(inner)) = launched.adapter.frame_scene(&tab.target_id, &src).await {
                if let Ok(inner) = Scene::parse(&inner) {
                    loaded.insert(index, inner);
                }
            }
        }
        scene.embed_frames(loaded);
        let mut images = HashMap::new();
        let wanted: Vec<(String, String)> = scene
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Image { id, src, rect, .. } if rect.y < height => {
                    Some((id.clone(), src.clone()))
                }
                _ => None,
            })
            .take(60)
            .collect();
        for (id, src) in wanted {
            if images.contains_key(&src) {
                continue;
            }
            let decoded = if let Some(bytes) = rover::media::data_url_bytes(&src) {
                rover::media::decode(&bytes).ok()
            } else if let Ok(bytes) = launched.adapter.read_image(&tab.target_id, &id, &src).await {
                rover::media::decode(&bytes).ok()
            } else {
                None
            };
            if let Some(image) = decoded {
                images.insert(src, Arc::new(image));
            }
        }
        if let Some(limit) = std::env::var("ROVER_DUMP_Y")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
        {
            for item in scene.items.iter().filter(|item| item.rect().y < limit) {
                eprintln!("  {item:?}");
            }
        }
        if std::env::var("ROVER_DUMP_FONTS").is_ok() {
            for rule in &scene.fonts {
                eprintln!("  rule {rule:?}");
            }
        }
        let mut book = rover::render::fonts::FontBook::default();
        for _ in 0..2 {
            let plan = book.plan(&scene);
            for sheet in plan.sheets {
                let css = launched
                    .adapter
                    .read_image(&tab.target_id, "", &sheet)
                    .await;
                book.insert_sheet(
                    &sheet,
                    css.ok()
                        .map(|b| String::from_utf8_lossy(&b).into_owned())
                        .as_deref(),
                );
            }
            for font in plan.fonts {
                let data = match launched.adapter.read_image(&tab.target_id, "", &font).await {
                    Ok(bytes) => rover::render::fonts::to_sfnt(&bytes),
                    Err(_) => None,
                };
                if let (Ok(dir), Some(bytes)) = (std::env::var("ROVER_SAVE_FONTS"), data.as_ref()) {
                    let name = font.rsplit('/').next().unwrap_or("font");
                    let _ = std::fs::write(
                        std::path::Path::new(&dir).join(format!("{name}.ttf")),
                        bytes,
                    );
                }
                eprintln!(
                    "  font {font}: {} cff2={} glyf={} fvar={}",
                    data.as_ref().map_or(0, Vec::len),
                    data.as_ref()
                        .is_some_and(|d| rover::render::fonts::has_table(d, b"CFF2")),
                    data.as_ref()
                        .is_some_and(|d| rover::render::fonts::has_table(d, b"glyf")),
                    data.as_ref()
                        .is_some_and(|d| rover::render::fonts::has_table(d, b"fvar"))
                );
                book.insert_font(&font, data);
            }
        }
        let fonts = book.database(&scene, &rover::render::paint::system_fonts());
        eprintln!("  web fonts: {}", fonts.is_some());
        let started = std::time::Instant::now();
        let band = paint_band(&BandRequest {
            scene: Arc::new(scene.clone()),
            images,
            top: 0.0,
            height,
            scale: 1.0,
            fonts,
        })
        .expect("paint");
        eprintln!(
            "{site}: {} items, {} hits, page {}x{}, read {read:?}, paint {:?}",
            scene.items.len(),
            scene.hits.len(),
            scene.width,
            scene.height,
            started.elapsed()
        );
        band.image
            .save(out.join(format!("site{n}.png")))
            .expect("save");
        let _ = launched.adapter.close_tab(&tab.target_id).await;
    }
    let _ = launched.adapter.disconnect().await;
}

/// Gradients, paint layers, hidden content, masks and blend modes as the
/// browser reports them.
#[tokio::test]
async fn scene_reports_gradients_paint_layers_and_hidden_content() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::scene::{Item, Scene};

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let html = r#"<!DOCTYPE html><html><body style="margin:0">
      <div style="width:200px;height:50px;background:linear-gradient(to right, rgb(255,0,0) 0%, rgb(0,255,0) 40%, rgb(0,0,255) 100%)"></div>
      <div style="width:100px;height:100px;background:radial-gradient(circle at 25% 75%, rgb(1,2,3), rgba(0,0,0,0) 80px)"></div>
      <div style="width:200px;height:20px;background:repeating-linear-gradient(90deg, rgb(9,9,9) 0 5px, rgb(8,8,8) 5px 10px)"></div>
      <div style="width:100px;height:40px;background:linear-gradient(rgba(10,10,10,.5), rgba(10,10,10,.5)), linear-gradient(rgb(20,20,20), rgb(21,21,21))"></div>
      <div style="width:60px;height:30px;background:linear-gradient(rgb(30,30,30), rgb(31,31,31)) 0 0 / 20px 30px repeat-x"></div>
      <div style="position:relative;height:60px">
        <div style="position:absolute;left:0;top:0;width:40px;height:40px;background:rgb(40,40,40)"></div>
        <div style="float:left;width:40px;height:40px;background:rgb(41,41,41)"></div>
        <div style="margin-top:-20px;height:40px;background:rgb(42,42,42)">covered</div>
      </div>
      <details><summary>sum</summary><p>HIDDEN BODY</p></details>
      <div style="width:80px;height:20px;background:rgb(50,50,50);-webkit-mask-image:linear-gradient(to right, black, transparent);mix-blend-mode:multiply">fade</div>
    </body></html>"#;
    let profile = std::env::temp_dir().join(format!("rover-scene-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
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

    let gradients: Vec<_> = scene
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Box { grad: Some(g), .. } => Some(g),
            _ => None,
        })
        .collect();
    let three = gradients
        .iter()
        .find(|g| g.st.len() == 3)
        .expect("three stops");
    assert!((three.angle - 90.0).abs() < 0.1);
    assert!((three.st[1].p - 0.4).abs() < 0.01, "stop position is kept");
    let radial = gradients.iter().find(|g| g.k == "r").expect("radial");
    assert!((radial.cx - 25.0).abs() < 0.5 && (radial.cy - 75.0).abs() < 0.5);
    assert!(
        (radial.rx - 106.07).abs() < 0.5,
        "farthest-corner radius {}",
        radial.rx
    );
    assert!(
        (radial.st[1].p - 80.0 / 106.07).abs() < 0.01,
        "stop at 80px"
    );
    assert_eq!(radial.st[1].c[3], 0);
    assert_eq!(
        radial.st[1].c[..3],
        [1, 2, 3],
        "a clear stop keeps its neighbor's color"
    );
    assert!(
        gradients.iter().any(|g| g.rep && g.st.len() >= 4),
        "repeating gradient"
    );
    // Two layers: the bottom one is reported first.
    let layers: Vec<_> = gradients
        .iter()
        .filter(|g| {
            g.st.iter()
                .any(|s| s.c[..3] == [10, 10, 10] || s.c[..3] == [20, 20, 20])
        })
        .collect();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].st[0].c[..3], [20, 20, 20], "bottom layer first");
    let tiled = gradients
        .iter()
        .find(|g| g.tile.is_some())
        .expect("tiled gradient");
    assert_eq!(tiled.tile, Some([0.0, 0.0, 20.0, 30.0]));
    assert!(tiled.trep);

    // Block backgrounds paint first, then floats, then inline content, and a
    // positioned box paints above all of them.
    let at = |wanted: [u8; 3]| {
        scene
            .items
            .iter()
            .position(|item| matches!(item, Item::Box { bg: Some(bg), .. } if bg[..3] == wanted))
            .expect("box")
    };
    let (positioned, floated, block) = (at([40, 40, 40]), at([41, 41, 41]), at([42, 42, 42]));
    assert!(block < floated, "a float paints above block backgrounds");
    assert!(
        floated < positioned,
        "positioned content paints above floats"
    );
    let covered = scene
        .items
        .iter()
        .position(|item| matches!(item, Item::Text { s, .. } if s == "covered"))
        .expect("text");
    assert!(covered > floated, "inline text paints above the float");

    assert!(
        !scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Text { s, .. } if s.contains("HIDDEN"))),
        "the body of a closed <details> is not painted"
    );
    assert!(
        scene
            .items
            .iter()
            .any(|item| matches!(item, Item::Text { s, .. } if s == "sum"))
    );
    assert!(scene.items.iter().any(|item| matches!(
        item,
        Item::Box { fx: Some(fx), .. } if fx.mask.is_some() && fx.blend == "multiply"
    )));
}

/// `@font-face` rules the page can read come with the scene. Style sheets from
/// another site are fetched by Rover and parsed there.
#[tokio::test]
async fn web_font_rules_come_from_readable_and_foreign_sheets() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::fonts::{FontBook, parse_sheet};
    use rover::render::scene::Scene;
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
                let (kind, body) = if path.starts_with("/x.css") {
                    (
                        "text/css",
                        "@font-face{font-family:'Foreign Face';font-weight:700;src:url(f/foreign.woff2) format('woff2')}"
                            .to_string(),
                    )
                } else {
                    (
                        "text/html",
                        format!(
                            "<style>@font-face{{font-family:'Inline Face';font-weight:300 700;src:url(/a.woff2) format('woff2'),url(/a.woff) format('woff')}}</style>\
                             <link rel=stylesheet href='http://localhost:{port}/x.css'>\
                             <p style=\"font-family:'Inline Face','Foreign Face',serif\">words</p>"
                        ),
                    )
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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
        mute_audio: true,
        protected_video: false,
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
        .page_scene(&tab.target_id, 600, 400)
        .await
        .expect("scene");
    let scene = Scene::parse(&text).expect("parse");
    let inline = scene
        .fonts
        .iter()
        .find(|rule| rule.family == "Inline Face")
        .expect("the page's own rule is reported");
    assert_eq!((inline.lo, inline.hi), (300, 700), "variable weight range");
    assert_eq!(inline.src.len(), 2);
    assert_eq!(inline.src[0].0, format!("http://127.0.0.1:{port}/a.woff2"));
    assert_eq!(scene.sheets, vec![format!("http://localhost:{port}/x.css")]);

    let css = launched
        .adapter
        .read_image(&tab.target_id, "", &scene.sheets[0])
        .await
        .expect("Rover can fetch a sheet the page cannot read");
    let _ = launched.adapter.disconnect().await;
    let css = String::from_utf8(css).expect("text");
    let rules = parse_sheet(&css, &scene.sheets[0]);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].family, "Foreign Face");
    assert_eq!(
        rules[0].src[0].0,
        format!("http://localhost:{port}/f/foreign.woff2")
    );

    // The text asks for both families, so both files are planned once the
    // foreign sheet is known.
    let mut book = FontBook::default();
    let plan = book.plan(&scene);
    assert_eq!(plan.sheets.len(), 1);
    assert_eq!(plan.fonts, vec![format!("http://127.0.0.1:{port}/a.woff2")]);
    assert!(book.insert_sheet(&scene.sheets[0], Some(&css)));
    let more = book.plan(&scene);
    assert_eq!(
        more.fonts,
        vec![format!("http://localhost:{port}/f/foreign.woff2")]
    );
}

/// An inline SVG that draws a symbol defined elsewhere on the page, with its
/// color coming from a style sheet, still comes out with its pixels.
#[tokio::test]
async fn inline_svg_icons_keep_symbols_and_inherited_paint() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::scene::{Item, Scene};

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let html = r##"<!DOCTYPE html><html><head><style>.icon{fill:rgb(200,0,0);width:20px;height:20px}</style></head><body style="margin:0">
      <svg style="display:none"><symbol id="sq" viewBox="0 0 10 10"><rect width="10" height="10"/></symbol></svg>
      <svg class="icon"><use href="#sq"/></svg>
    </body></html>"##;
    let profile = std::env::temp_dir().join(format!("rover-scene-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
    };
    let mut launched = launch(&browser, request).await.expect("launch");
    let url = format!("data:text/html,{}", urlencoding::encode(html));
    let tab = launched.adapter.create_tab(Some(&url)).await.expect("tab");
    let text = launched
        .adapter
        .page_scene(&tab.target_id, 400, 300)
        .await
        .expect("scene");
    let scene = Scene::parse(&text).expect("parse");
    let (id, src) = scene
        .items
        .iter()
        .find_map(|item| match item {
            Item::Image { id, src, rect, .. } if src.starts_with("rover-svg:") && rect.w > 10.0 => {
                Some((id.clone(), src.clone()))
            }
            _ => None,
        })
        .expect("the visible svg is reported");
    let bytes = launched
        .adapter
        .read_image(&tab.target_id, &id, &src)
        .await
        .expect("svg bytes");
    let _ = launched.adapter.disconnect().await;
    let image = rover::media::decode(&bytes).expect("decodes").to_rgba8();
    let center = image.get_pixel(image.width() / 2, image.height() / 2).0;
    assert!(
        center[0] > 180 && center[1] < 40 && center[3] > 200,
        "the symbol is drawn in the page's fill color: {center:?}"
    );
}

/// Controlled layouts: a full-width header, a centered fixed-width container
/// and two columns land where the browser put them, across the whole
/// requested width, and the painted pixels agree.
#[tokio::test]
async fn layouts_use_the_whole_requested_viewport() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::paint::{BandRequest, paint_band};
    use rover::render::scene::Scene;
    use std::collections::HashMap;

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let html = r#"<!DOCTYPE html><html><body style="margin:0;background:rgb(250,250,250)">
      <div style="height:40px;background:rgb(10,20,30)"></div>
      <div style="width:800px;margin:20px auto;height:100px;background:rgb(200,10,10)"></div>
      <div style="display:flex;height:80px"><div style="flex:1;background:rgb(10,200,10)"></div><div style="flex:1;background:rgb(10,10,200)"></div></div>
    </body></html>"#;
    let profile = std::env::temp_dir().join(format!("rover-scene-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
    };
    let mut launched = launch(&browser, request).await.expect("launch");
    let url = format!("data:text/html,{}", urlencoding::encode(html));
    let tab = launched.adapter.create_tab(Some(&url)).await.expect("tab");
    let text = launched
        .adapter
        .page_scene(&tab.target_id, 1600, 700)
        .await
        .expect("scene");
    let _ = launched.adapter.disconnect().await;
    let scene = Scene::parse(&text).expect("parse");
    assert_eq!(scene.width, 1600.0, "layout uses the requested width");
    let band = paint_band(&BandRequest {
        scene: std::sync::Arc::new(scene.clone()),
        images: HashMap::new(),
        top: 0.0,
        height: 300.0,
        scale: 1.0,
        fonts: None,
    })
    .expect("paint");
    let image = band.image.to_rgba8();
    let at = |x: u32, y: u32| {
        let p = image.get_pixel(x, y);
        [p[0], p[1], p[2]]
    };
    assert_eq!(at(1590, 10), [10, 20, 30], "header spans the full width");
    assert_eq!(at(800, 100), [200, 10, 10], "container is centered");
    assert_eq!(
        at(390, 100),
        [250, 250, 250],
        "margin is left of the container"
    );
    assert_eq!(
        at(1210, 100),
        [250, 250, 250],
        "margin is right of the container"
    );
    assert_eq!(at(400, 180), [10, 200, 10], "first column");
    assert_eq!(at(1200, 180), [10, 10, 200], "second column");
}

/// `ROVER_SCENE_URL=https://en.wikipedia.org/wiki/Cheese cargo test --test chromium_live image_read_timing -- --ignored --nocapture`
#[tokio::test]
#[ignore = "needs network access; set ROVER_SCENE_URL"]
async fn image_read_timing() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::render::scene::Scene;
    use std::time::Instant;

    let (Some(browser), Ok(url)) = (first_chromium(), std::env::var("ROVER_SCENE_URL")) else {
        return;
    };
    let profile = std::env::temp_dir().join(format!("rover-time-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
    };
    let mut launched = launch(&browser, request).await.expect("launch");
    let tab = launched.adapter.create_tab(Some(&url)).await.expect("tab");
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    let text = launched
        .adapter
        .page_scene(&tab.target_id, 900, 700)
        .await
        .expect("scene");
    let scene = Scene::parse(&text).expect("parse");
    let jobs: Vec<(String, String)> = scene.image_sources().into_iter().take(6).collect();
    let start = Instant::now();
    let mut one_by_one = 0;
    for (id, src) in &jobs {
        if launched
            .adapter
            .read_image(&tab.target_id, id, src)
            .await
            .is_ok()
        {
            one_by_one += 1;
        }
    }
    let serial = start.elapsed();
    let start = Instant::now();
    let batch = launched
        .adapter
        .read_images(&tab.target_id, jobs.clone())
        .await;
    let parallel = start.elapsed();
    let ok = batch.iter().filter(|(_, r)| r.is_ok()).count();
    eprintln!(
        "{} images: one by one {serial:?} ({one_by_one} ok), batched {parallel:?} ({ok} ok)",
        jobs.len()
    );
    // Fetch by address, as fonts and style sheets are.
    let by_url: Vec<(String, String)> = jobs
        .iter()
        .map(|(_, src)| (String::new(), src.clone()))
        .collect();
    let start = Instant::now();
    let mut serial_ok = 0;
    for (id, src) in &by_url {
        if launched
            .adapter
            .read_image(&tab.target_id, id, src)
            .await
            .is_ok()
        {
            serial_ok += 1;
        }
    }
    let serial = start.elapsed();
    let start = Instant::now();
    let batch = launched.adapter.read_images(&tab.target_id, by_url).await;
    let parallel = start.elapsed();
    let ok = batch.iter().filter(|(_, r)| r.is_ok()).count();
    eprintln!("by address: one by one {serial:?} ({serial_ok} ok), batched {parallel:?} ({ok} ok)");
    let _ = launched.adapter.disconnect().await;
}

/// `ROVER_SCENE_URL=https://www.bbc.com cargo test --test chromium_live open_timing -- --ignored --nocapture`
#[tokio::test]
#[ignore = "needs network access; set ROVER_SCENE_URL"]
async fn open_timing() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use std::time::Instant;

    let (Some(browser), Ok(url)) = (first_chromium(), std::env::var("ROVER_SCENE_URL")) else {
        return;
    };
    let profile = std::env::temp_dir().join(format!("rover-open-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
    };
    let mut launched = launch(&browser, request).await.expect("launch");
    let blank = launched.adapter.create_tab(None).await.expect("tab");
    let start = Instant::now();
    let _ = launched.adapter.open_url(&blank.target_id, &url).await;
    let navigate = start.elapsed();
    let start = Instant::now();
    let _ = launched.adapter.page_state(&blank.target_id).await;
    let state = start.elapsed();
    let start = Instant::now();
    let _ = launched.adapter.page_content(&blank.target_id).await;
    let content = start.elapsed();
    let start = Instant::now();
    let _ = launched
        .adapter
        .page_scene(&blank.target_id, 900, 700)
        .await;
    let scene = start.elapsed();
    eprintln!("navigate {navigate:?}, state {state:?}, content {content:?}, scene {scene:?}");
    let _ = launched.adapter.disconnect().await;
}

/// Leaving a page while pictures are queued must answer every picture and
/// keep the engine responsive.
#[tokio::test]
#[ignore = "needs network access"]
async fn leaving_a_page_answers_queued_pictures() {
    use rover::browser::runtime::{EngineCommand, EngineEvent, EngineHandle};
    use rover::browser::types::LaunchRequest;
    use std::collections::HashSet;
    use std::time::Duration;

    let Some(browser) = first_chromium() else {
        return;
    };
    let profile = std::env::temp_dir().join(format!("rover-leave-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
    };
    let mut engine = EngineHandle::spawn();
    engine.send(EngineCommand::Launch { browser, request });
    engine.send(EngineCommand::NewTab {
        url: Some("https://en.wikipedia.org/wiki/Cheese".into()),
    });
    let mut tab = String::new();
    let mut sources = Vec::new();
    let limit = tokio::time::Instant::now() + Duration::from_secs(40);
    while sources.is_empty() && tokio::time::Instant::now() < limit {
        let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(20), engine.recv()).await
        else {
            break;
        };
        match event {
            EngineEvent::TabOpened { tab: id, .. } => {
                tab = id;
                engine.send(EngineCommand::Scene {
                    tab: tab.clone(),
                    width: 900,
                    height: 700,
                    view_y: 0.0,
                });
            }
            EngineEvent::Scene { scene, .. } => {
                sources = scene.image_sources();
            }
            EngineEvent::Page { .. } => engine.send(EngineCommand::Scene {
                tab: tab.clone(),
                width: 900,
                height: 700,
                view_y: 0.0,
            }),
            _ => {}
        }
    }
    assert!(!sources.is_empty(), "the page had no pictures");
    let wanted: HashSet<String> = sources.iter().map(|(_, src)| src.clone()).collect();
    for chunk in sources.chunks(3) {
        engine.send(EngineCommand::FetchImages {
            tab: tab.clone(),
            images: chunk.to_vec(),
        });
    }
    engine.send(EngineCommand::Navigate {
        tab: tab.clone(),
        url: "data:text/html,<title>gone</title>left".into(),
    });
    let mut answered = HashSet::new();
    let mut left = false;
    let limit = tokio::time::Instant::now() + Duration::from_secs(20);
    while (answered.len() < wanted.len() || !left) && tokio::time::Instant::now() < limit {
        let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(10), engine.recv()).await
        else {
            break;
        };
        match event {
            EngineEvent::ImageReady { src, .. } => {
                answered.insert(src);
            }
            EngineEvent::Page { state, .. } if state.url.starts_with("data:") => left = true,
            _ => {}
        }
    }
    eprintln!(
        "pictures answered {}/{}, reached new page: {left}",
        answered.len(),
        wanted.len()
    );
    assert!(left, "the engine never reached the new page");
    assert_eq!(answered.len(), wanted.len(), "some pictures got no answer");
}

/// Pictures fetched once are saved to disk and served from there afterwards.
#[tokio::test]
#[ignore = "needs network access"]
async fn pictures_are_served_from_the_disk_cache() {
    use rover::browser::runtime::{EngineCommand, EngineEvent, EngineHandle};
    use rover::browser::types::LaunchRequest;
    use std::collections::HashSet;
    use std::time::{Duration, Instant};

    let Some(browser) = first_chromium() else {
        return;
    };
    let profile = std::env::temp_dir().join(format!("rover-disk-{}", uuid::Uuid::new_v4()));
    let cache = profile.join("resources");
    let request = LaunchRequest {
        profile_dir: profile.join("profile"),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
    };
    let mut engine = EngineHandle::spawn();
    engine.send(EngineCommand::SetResourceCache {
        dir: Some(cache.clone()),
    });
    engine.send(EngineCommand::Launch { browser, request });
    engine.send(EngineCommand::NewTab {
        url: Some("https://en.wikipedia.org/wiki/Cheese".into()),
    });
    let mut tab = String::new();
    let mut sources = Vec::new();
    let limit = tokio::time::Instant::now() + Duration::from_secs(40);
    while sources.is_empty() && tokio::time::Instant::now() < limit {
        let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(20), engine.recv()).await
        else {
            break;
        };
        match event {
            EngineEvent::TabOpened { tab: id, .. } => {
                tab = id;
            }
            EngineEvent::Page { .. } => engine.send(EngineCommand::Scene {
                tab: tab.clone(),
                width: 900,
                height: 700,
                view_y: 0.0,
            }),
            EngineEvent::Scene { scene, .. } => sources = scene.image_sources(),
            _ => {}
        }
    }
    sources.retain(|(_, src)| src.starts_with("http"));
    sources.truncate(24);
    assert!(!sources.is_empty(), "the page had no pictures");
    let round = async |engine: &mut EngineHandle| {
        engine.send(EngineCommand::FetchImages {
            tab: tab.clone(),
            images: sources.clone(),
        });
        let start = Instant::now();
        let mut done = HashSet::new();
        let mut decoded = 0;
        while done.len() < sources.len() {
            let Ok(Some(event)) =
                tokio::time::timeout(Duration::from_secs(20), engine.recv()).await
            else {
                break;
            };
            if let EngineEvent::ImageReady { src, image, .. } = event {
                if image.is_some() {
                    decoded += 1;
                }
                done.insert(src);
            }
        }
        (start.elapsed(), decoded)
    };
    let (cold, cold_ok) = round(&mut engine).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let files = std::fs::read_dir(&cache).map_or(0, std::iter::Iterator::count);
    let (warm, warm_ok) = round(&mut engine).await;
    eprintln!(
        "{} pictures: from the browser {cold:?} ({cold_ok} decoded), from disk {warm:?} ({warm_ok} decoded), {files} files saved",
        sources.len()
    );
    assert!(files > 0, "nothing was saved");
    assert_eq!(
        cold_ok, warm_ok,
        "disk copies must decode like the originals"
    );
    let _ = std::fs::remove_dir_all(&profile);
}

#[tokio::test]
async fn typing_reaches_a_page_field_as_real_key_events() {
    use rover::browser::factory::launch;
    use rover::browser::types::LaunchRequest;
    use rover::interaction::{InputEvent, Key, PageKey};

    let Some(browser) = first_chromium() else {
        eprintln!("skipping live browser test: no Chromium-family browser is installed");
        return;
    };
    let profile = std::env::temp_dir().join(format!("rover-typing-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: true,
        protected_video: false,
    };
    let html = r#"<!DOCTYPE html><html><body style="margin:0">
      <input id="f" style="position:absolute;left:10px;top:10px;width:300px;height:30px">
      <script>
        var f = document.getElementById('f'), trusted = true;
        f.addEventListener('keydown', function(e) { trusted = trusted && e.isTrusted; });
        function show() { document.title = 'v=' + f.value + ' trusted=' + trusted; }
        f.addEventListener('input', show);
      </script></body></html>"#;
    let url = format!("data:text/html,{}", urlencoding::encode(html));
    let mut launched = launch(&browser, request).await.expect("launch");
    let tab = launched.adapter.create_tab(Some(&url)).await.expect("tab");
    let target = tab.target_id.clone();

    let click = InputEvent::Click { x: 50, y: 25 };
    let outcome = launched
        .adapter
        .input(&target, &click)
        .await
        .expect("click");
    assert!(outcome.editable, "the click should focus the field");
    launched
        .adapter
        .input(&target, &InputEvent::Text("hello".into()))
        .await
        .expect("text");
    launched
        .adapter
        .input(&target, &InputEvent::Key(PageKey::plain(Key::Backspace)))
        .await
        .expect("backspace");
    launched
        .adapter
        .input(&target, &InputEvent::Text("p!".into()))
        .await
        .expect("more text");
    let state = launched.adapter.page_state(&target).await.expect("state");
    assert_eq!(state.title, "v=hellp! trusted=true");

    let blur = launched
        .adapter
        .input(&target, &InputEvent::Blur)
        .await
        .expect("blur");
    assert!(!blur.focused, "blur should remove the focus");
    let _ = launched.adapter.disconnect().await;
    let _ = std::fs::remove_dir_all(profile);
}
