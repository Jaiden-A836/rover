//! The state behind the Browsers screen: what was found on this computer and
//! what the vendors said is newest. Slow work runs on its own thread and
//! reports back through a channel, so the interface never waits.

use crate::browser::types::BrowserRecord;
use crate::browser::update::feed::{self, Feed, FeedError, HttpFeed};
use crate::browser::update::product::{FeedKind, Product};
use crate::browser::update::system::{RealSystem, System};
use crate::browser::update::version::Version;
use crate::browser::update::{
    Inspection, Latest, Platform, Refusal, Status, feeds_to_check, fetch_latest, inspect, status,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Results from the worker threads.
#[derive(Debug)]
pub enum UpdateMsg {
    /// What is installed, by browser id.
    Inspected(Vec<(String, Inspection)>),
    /// The vendors' answers.
    Checked(BTreeMap<FeedKind, Result<Version, FeedError>>),
}

/// What the Browsers screen knows about each engine.
pub struct UpdateBoard {
    inspections: HashMap<String, Inspection>,
    latest: HashMap<String, Latest>,
    inspecting: bool,
    /// A vendor check is running.
    pub checking: bool,
    platform: Platform,
    system: Arc<dyn System + Send + Sync>,
    feed: Arc<dyn Feed + Send + Sync>,
    tx: UnboundedSender<UpdateMsg>,
    /// Worker results, read by the main loop.
    pub rx: UnboundedReceiver<UpdateMsg>,
}

impl std::fmt::Debug for UpdateBoard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateBoard")
            .field("inspections", &self.inspections.len())
            .field("checking", &self.checking)
            .finish()
    }
}

impl Default for UpdateBoard {
    fn default() -> Self {
        Self::with(
            Platform::current(),
            Arc::new(RealSystem),
            Arc::new(HttpFeed),
        )
    }
}

impl UpdateBoard {
    /// A board using the given computer and feed.
    pub fn with(
        platform: Platform,
        system: Arc<dyn System + Send + Sync>,
        feed: Arc<dyn Feed + Send + Sync>,
    ) -> Self {
        let (tx, rx) = unbounded_channel();
        Self {
            inspections: HashMap::new(),
            latest: HashMap::new(),
            inspecting: false,
            checking: false,
            platform,
            system,
            feed,
            tx,
            rx,
        }
    }

    /// Read versions and install sources, unless that already happened or is
    /// in progress. This looks only at this computer.
    pub fn inspect_if_needed(&mut self, browsers: &[BrowserRecord]) {
        let missing = browsers
            .iter()
            .any(|browser| !self.inspections.contains_key(&browser.id));
        if missing && !self.inspecting {
            self.inspect_now(browsers);
        }
    }

    fn inspect_now(&mut self, browsers: &[BrowserRecord]) {
        self.inspecting = true;
        let records = browsers.to_vec();
        let system = Arc::clone(&self.system);
        let platform = self.platform;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(UpdateMsg::Inspected(inspect_all(
                &*system, platform, &records,
            )));
        });
    }

    /// Start a check of the vendors' newest versions. Returns the servers that
    /// will be contacted, or why nothing will be.
    ///
    /// Nothing is contacted in a private session, and nothing is contacted
    /// for a browser Rover has no feed for. Installed versions are read again
    /// first, so a browser updated since the screen opened is seen as updated.
    pub fn check(
        &mut self,
        private_session: bool,
        browsers: &[BrowserRecord],
    ) -> Result<Vec<&'static str>, Refusal> {
        let kinds = feeds_to_check(private_session, browsers.iter().map(Product::of))?;
        if self.checking {
            return Ok(hosts(&kinds));
        }
        self.checking = true;
        self.inspecting = true;
        for browser in browsers {
            if Product::of(browser).feed().is_some() {
                self.latest.insert(browser.id.clone(), Latest::Checking);
            }
        }
        let records = browsers.to_vec();
        let system = Arc::clone(&self.system);
        let feed = Arc::clone(&self.feed);
        let platform = self.platform;
        let tx = self.tx.clone();
        let wanted = kinds.clone();
        std::thread::spawn(move || {
            let _ = tx.send(UpdateMsg::Inspected(inspect_all(
                &*system, platform, &records,
            )));
            let _ = tx.send(UpdateMsg::Checked(fetch_latest(&*feed, platform, &wanted)));
        });
        Ok(hosts(&kinds))
    }

    /// Take a worker's result.
    pub fn apply(&mut self, message: UpdateMsg, browsers: &[BrowserRecord]) {
        match message {
            UpdateMsg::Inspected(found) => {
                self.inspecting = false;
                self.inspections.extend(found);
            }
            UpdateMsg::Checked(answers) => {
                self.checking = false;
                for browser in browsers {
                    let Some(kind) = Product::of(browser).feed() else {
                        continue;
                    };
                    let latest = match answers.get(&kind) {
                        Some(Ok(version)) => Latest::Known(version.clone()),
                        Some(Err(error)) => Latest::Failed(error.to_string()),
                        None => Latest::Failed("no answer".into()),
                    };
                    self.latest.insert(browser.id.clone(), latest);
                }
            }
        }
    }

    /// What is known about an installed browser.
    pub fn inspection(&self, id: &str) -> Option<&Inspection> {
        self.inspections.get(id)
    }

    /// What is known about a browser's newest version.
    pub fn latest(&self, browser: &BrowserRecord) -> Latest {
        if Product::of(browser).feed().is_none() {
            return Latest::Unsupported;
        }
        self.latest.get(&browser.id).cloned().unwrap_or_default()
    }

    /// Where a browser stands, once it has been inspected.
    pub fn status(&self, browser: &BrowserRecord) -> Option<Status> {
        let inspection = self.inspection(&browser.id)?;
        Some(status(inspection, &self.latest(browser)))
    }
}

fn inspect_all(
    system: &dyn System,
    platform: Platform,
    records: &[BrowserRecord],
) -> Vec<(String, Inspection)> {
    records
        .iter()
        .map(|record| (record.id.clone(), inspect(system, platform, record)))
        .collect()
}

fn hosts(kinds: &[FeedKind]) -> Vec<&'static str> {
    let mut hosts: Vec<&'static str> = kinds.iter().map(|kind| feed::host(*kind)).collect();
    hosts.dedup();
    hosts
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::browser::types::{BrowserFamily, BrowserSource};
    use crate::browser::update::feed::FakeFeed;
    use crate::browser::update::system::FakeSystem;
    use std::path::PathBuf;

    const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

    fn record(id: &str, name: &str, family: BrowserFamily, exe: &str) -> BrowserRecord {
        BrowserRecord {
            id: id.into(),
            name: name.into(),
            family,
            executable: PathBuf::from(exe),
            profile_dir: None,
            extra_args: Vec::new(),
            source: BrowserSource::Discovered,
        }
    }

    fn browsers() -> Vec<BrowserRecord> {
        vec![
            record(
                "google-chrome",
                "Google Chrome",
                BrowserFamily::Chromium,
                CHROME,
            ),
            record(
                "brave",
                "Brave",
                BrowserFamily::Chromium,
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            ),
            record(
                "safari",
                "Safari",
                BrowserFamily::Safari,
                "/Applications/Safari.app/Contents/MacOS/Safari",
            ),
        ]
    }

    fn board(feed: FakeFeed) -> (UpdateBoard, Arc<FakeFeed>) {
        let system = FakeSystem::default().file(CHROME, "").file(
            "/Applications/Google Chrome.app/Contents/Info.plist",
            "<key>CFBundleShortVersionString</key><string>130.0.6723.92</string>",
        );
        let feed = Arc::new(feed);
        let board = UpdateBoard::with(
            Platform::MacOs,
            Arc::new(system),
            feed.clone() as Arc<dyn Feed + Send + Sync>,
        );
        (board, feed)
    }

    fn drain(board: &mut UpdateBoard, browsers: &[BrowserRecord], count: usize) {
        for _ in 0..count {
            let message = board.rx.blocking_recv().unwrap();
            board.apply(message, browsers);
        }
    }

    #[test]
    fn inspection_runs_once_and_never_contacts_a_vendor() {
        let list = browsers();
        let (mut board, feed) = board(FakeFeed::new(vec![]));
        board.inspect_if_needed(&list);
        board.inspect_if_needed(&list);
        drain(&mut board, &list, 1);
        assert!(board.rx.try_recv().is_err(), "only one inspection ran");
        assert!(feed.asked.lock().unwrap().is_empty());
        assert_eq!(board.status(&list[0]), Some(Status::NotChecked));
        board.inspect_if_needed(&list);
        assert!(board.rx.try_recv().is_err(), "nothing is left to inspect");
    }

    #[test]
    fn unsupported_browsers_stay_visible_with_a_reason() {
        let list = browsers();
        let (mut board, _) = board(FakeFeed::new(vec![]));
        board.inspect_if_needed(&list);
        drain(&mut board, &list, 1);
        assert_eq!(board.status(&list[1]), Some(Status::Unsupported));
        assert_eq!(board.status(&list[2]), Some(Status::Unsupported));
        assert!(board.inspection("safari").is_some());
    }

    #[test]
    fn a_check_reports_available_updates() {
        let list = browsers();
        let (mut board, feed) = board(FakeFeed::new(vec![(
            FeedKind::Chrome,
            Ok(Version::parse("131.0.6778.86").unwrap()),
        )]));
        let hosts = board.check(false, &list).unwrap();
        assert_eq!(hosts, ["versionhistory.googleapis.com"]);
        assert_eq!(board.latest(&list[0]), Latest::Checking);
        drain(&mut board, &list, 2);
        assert!(!board.checking);
        assert_eq!(
            board.status(&list[0]),
            Some(Status::Available {
                latest: Version::parse("131.0.6778.86").unwrap(),
                facilitated: true
            })
        );
        assert_eq!(*feed.asked.lock().unwrap(), vec![FeedKind::Chrome]);
    }

    #[test]
    fn a_failed_check_is_shown_not_hidden() {
        let list = browsers();
        let (mut board, _) = board(FakeFeed::new(vec![(
            FeedKind::Chrome,
            Err(FeedError::Status(500)),
        )]));
        board.check(false, &list).unwrap();
        drain(&mut board, &list, 2);
        assert_eq!(
            board.status(&list[0]),
            Some(Status::CheckFailed("the server answered 500".into()))
        );
    }

    #[test]
    fn private_session_never_contacts_a_vendor() {
        let list = browsers();
        let (mut board, feed) = board(FakeFeed::new(vec![(
            FeedKind::Chrome,
            Ok(Version::parse("131.0").unwrap()),
        )]));
        assert_eq!(board.check(true, &list), Err(Refusal::PrivateSession));
        assert!(!board.checking);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(board.rx.try_recv().is_err());
        assert!(feed.asked.lock().unwrap().is_empty());
    }

    #[test]
    fn nothing_is_contacted_without_a_supported_browser() {
        let list = vec![browsers().remove(2)];
        let (mut board, feed) = board(FakeFeed::new(vec![]));
        assert_eq!(board.check(false, &list), Err(Refusal::NothingToCheck));
        assert!(feed.asked.lock().unwrap().is_empty());
    }

    #[test]
    fn a_second_check_while_one_runs_starts_nothing() {
        let list = browsers();
        let (mut board, feed) = board(FakeFeed::new(vec![(
            FeedKind::Chrome,
            Ok(Version::parse("131.0").unwrap()),
        )]));
        board.check(false, &list).unwrap();
        board.check(false, &list).unwrap();
        drain(&mut board, &list, 2);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(board.rx.try_recv().is_err());
        assert_eq!(feed.asked.lock().unwrap().len(), 1);
    }
}
