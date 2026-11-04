//! Omnibox suggestions from local history, bookmarks, and past searches.
//!
//! Typed text stays on this computer. Rover does not ask a search engine for
//! suggestions.

use crate::bookmarks::BookmarkStore;
use crate::history::History;
use url::Url;

/// How many rows the address bar will offer.
const LIMIT: usize = 8;

/// One row under the address bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// What the row represents.
    pub kind: SuggestionKind,
    /// Main label.
    pub primary: String,
    /// Secondary label, such as a URL.
    pub detail: String,
    /// Text the address bar should submit.
    pub value: String,
}

/// Where a suggestion came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionKind {
    /// The text the user is typing, sent to the configured search engine.
    Search,
    /// A query previously submitted through the configured search engine.
    RecentSearch,
    /// A saved bookmark.
    Bookmark,
    /// A page in local history.
    History,
}

/// Build the suggestion list for the current address-bar text.
pub fn suggestions(
    query: &str,
    history: &History,
    bookmarks: &BookmarkStore,
    search_template: &str,
    history_enabled: bool,
) -> Vec<Suggestion> {
    let query = query.trim();
    let terms = terms(query);
    let search_host = search_host(search_template);
    let mut ranked = Vec::new();
    if query.is_empty() {
        if history_enabled {
            push_ranked(
                &mut ranked,
                0,
                past_searches(history, search_host.as_deref(), &terms, true),
            );
            push_ranked(
                &mut ranked,
                1,
                pages(history, search_host.as_deref(), &terms, query),
            );
        }
        push_ranked(&mut ranked, 2, bookmarks_for(bookmarks, &terms, query));
    } else {
        let mut pages = if history_enabled {
            pages(history, search_host.as_deref(), &terms, query)
        } else {
            Vec::new()
        };
        let mut saved = bookmarks_for(bookmarks, &terms, query);
        let (prefix_pages, other_pages) = split_prefix(&mut pages, query);
        let (prefix_saved, other_saved) = split_prefix(&mut saved, query);
        push_ranked(&mut ranked, 0, prefix_saved);
        push_ranked(&mut ranked, 1, prefix_pages);
        push_ranked(&mut ranked, 2, other_saved);
        push_ranked(&mut ranked, 3, other_pages);
        if history_enabled {
            push_ranked(
                &mut ranked,
                4,
                past_searches(history, search_host.as_deref(), &terms, false),
            );
        }
        if !ranked
            .iter()
            .any(|(_, row)| row.value.eq_ignore_ascii_case(query))
        {
            ranked.push((
                5,
                Suggestion {
                    kind: SuggestionKind::Search,
                    primary: query.to_string(),
                    detail: "Search the web".into(),
                    value: query.to_string(),
                },
            ));
        }
    }
    let mut seen = Vec::new();
    ranked
        .into_iter()
        .filter_map(|(_, row)| {
            let key = row.value.to_ascii_lowercase();
            if seen.iter().any(|item: &String| item == &key) {
                return None;
            }
            seen.push(key);
            Some(row)
        })
        .take(LIMIT)
        .collect()
}

fn push_ranked(rows: &mut Vec<(u8, Suggestion)>, rank: u8, items: Vec<Suggestion>) {
    rows.extend(items.into_iter().map(|item| (rank, item)));
}

fn split_prefix(rows: &mut Vec<Suggestion>, query: &str) -> (Vec<Suggestion>, Vec<Suggestion>) {
    let mut prefix = Vec::new();
    let mut rest = Vec::new();
    for row in rows.drain(..) {
        if prefixed(query, &row.primary, &row.detail) {
            prefix.push(row);
        } else {
            rest.push(row);
        }
    }
    (prefix, rest)
}

fn terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|term| term.to_ascii_lowercase())
        .filter(|term| !term.is_empty())
        .collect()
}

fn matches(text: &str, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let text = text.to_ascii_lowercase();
    terms.iter().all(|term| text.contains(term))
}

fn prefixed(query: &str, title: &str, url: &str) -> bool {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return false;
    }
    let bare = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    title.to_ascii_lowercase().starts_with(&query) || bare.to_ascii_lowercase().starts_with(&query)
}

fn search_host(template: &str) -> Option<String> {
    let sample = template.replace("{query}", "x");
    let url = Url::parse(&sample).ok()?;
    Some(normalize_host(url.host_str()?))
}

fn normalize_host(host: &str) -> String {
    host.trim_start_matches("www.").to_ascii_lowercase()
}

fn search_query(url: &str, search_host: Option<&str>) -> Option<String> {
    let search_host = search_host?;
    let parsed = Url::parse(url).ok()?;
    if normalize_host(parsed.host_str()?) != search_host {
        return None;
    }
    parsed.query_pairs().find_map(|(key, value)| {
        let value = value.trim().to_string();
        if matches!(key.as_ref(), "q" | "query" | "p") && !value.is_empty() {
            Some(value)
        } else {
            None
        }
    })
}

fn past_searches(
    history: &History,
    search_host: Option<&str>,
    terms: &[String],
    browsing: bool,
) -> Vec<Suggestion> {
    let mut seen = Vec::new();
    let mut rows = Vec::new();
    for entry in &history.entries {
        let Some(query) = search_query(&entry.url, search_host) else {
            continue;
        };
        let key = query.to_ascii_lowercase();
        if seen.iter().any(|item: &String| item == &key) {
            continue;
        }
        if !browsing && !matches(&query, terms) {
            continue;
        }
        seen.push(key);
        rows.push(Suggestion {
            kind: SuggestionKind::RecentSearch,
            primary: query.clone(),
            detail: "Recent search".into(),
            value: query,
        });
        if browsing && rows.len() == 3 {
            break;
        }
    }
    rows
}

fn pages(
    history: &History,
    search_host: Option<&str>,
    terms: &[String],
    query: &str,
) -> Vec<Suggestion> {
    let mut seen = Vec::new();
    let mut prefix = Vec::new();
    let mut rest = Vec::new();
    for entry in &history.entries {
        if search_query(&entry.url, search_host).is_some() {
            continue;
        }
        let key = entry.url.to_ascii_lowercase();
        if seen.iter().any(|item: &String| item == &key) {
            continue;
        }
        let hay = format!("{} {}", entry.title, entry.url);
        if !query.is_empty() && !matches(&hay, terms) {
            continue;
        }
        seen.push(key);
        let row = Suggestion {
            kind: SuggestionKind::History,
            primary: label(&entry.title, &entry.url),
            detail: entry.url.clone(),
            value: entry.url.clone(),
        };
        if prefixed(query, &entry.title, &entry.url) {
            prefix.push(row);
        } else {
            rest.push(row);
        }
        if query.is_empty() && seen.len() == 5 {
            break;
        }
    }
    prefix.append(&mut rest);
    prefix
}

fn bookmarks_for(bookmarks: &BookmarkStore, terms: &[String], query: &str) -> Vec<Suggestion> {
    let mut prefix = Vec::new();
    let mut rest = Vec::new();
    for item in bookmarks.search("") {
        let Some(url) = item.url else { continue };
        let hay = format!("{} {url}", item.title);
        if !query.is_empty() && !matches(&hay, terms) {
            continue;
        }
        let row = Suggestion {
            kind: SuggestionKind::Bookmark,
            primary: label(&item.title, &url),
            detail: url.clone(),
            value: url,
        };
        if prefixed(query, &item.title, &row.detail) {
            prefix.push(row);
        } else {
            rest.push(row);
        }
        if query.is_empty() && prefix.len() + rest.len() == 4 {
            break;
        }
    }
    prefix.append(&mut rest);
    prefix
}

fn label(title: &str, url: &str) -> String {
    let title = title.trim();
    if title.is_empty() || title == url {
        url.to_string()
    } else {
        title.to_string()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::bookmarks::BookmarkStore;

    const TEMPLATE: &str = "https://duckduckgo.com/?q={query}";

    fn sample() -> (History, BookmarkStore) {
        let mut history = History::default();
        history.record("https://duckduckgo.com/?q=rust+tui", "rust tui", true, 0);
        history.record("https://doc.rust-lang.org/book/", "The Rust Book", true, 0);
        history.record("https://example.com/news", "Example News", true, 0);
        let mut bookmarks = BookmarkStore::default();
        bookmarks
            .add_link(None, "Rust Docs", "https://doc.rust-lang.org/std/")
            .unwrap();
        (history, bookmarks)
    }

    #[test]
    fn empty_query_offers_recent_searches_pages_and_bookmarks() {
        let (history, bookmarks) = sample();
        let rows = suggestions("", &history, &bookmarks, TEMPLATE, true);
        assert_eq!(rows[0].kind, SuggestionKind::RecentSearch);
        assert_eq!(rows[0].value, "rust tui");
        assert!(rows.iter().any(|row| row.kind == SuggestionKind::History));
        assert!(rows.iter().any(|row| row.kind == SuggestionKind::Bookmark));
        assert!(rows.iter().all(|row| row.kind != SuggestionKind::Search));
    }

    #[test]
    fn typed_terms_match_titles_and_keep_a_web_search() {
        let (history, bookmarks) = sample();
        let rows = suggestions("rust book", &history, &bookmarks, TEMPLATE, true);
        assert_eq!(rows[0].value, "https://doc.rust-lang.org/book/");
        assert_eq!(rows.last().unwrap().kind, SuggestionKind::Search);
        assert_eq!(rows.last().unwrap().value, "rust book");
    }

    #[test]
    fn disabled_history_keeps_bookmarks_and_search() {
        let (history, bookmarks) = sample();
        let rows = suggestions("rust", &history, &bookmarks, TEMPLATE, false);
        assert!(rows.iter().all(|row| row.kind != SuggestionKind::History));
        assert!(
            rows.iter()
                .all(|row| row.kind != SuggestionKind::RecentSearch)
        );
        assert!(rows.iter().any(|row| row.kind == SuggestionKind::Bookmark));
        assert_eq!(rows.last().unwrap().detail, "Search the web");
    }
}
