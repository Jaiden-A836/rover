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
