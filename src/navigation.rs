//! Address-bar resolution.
//!
//! Rover decides whether the user typed a location or a search. The selected
//! browser then loads the resulting URL. Search engines are configuration,
//! not a built-in dependency.

use crate::error::RoverError;
use crate::security::{MAX_URL_LEN, bounded_text};

/// How an address-bar entry was interpreted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// A URL Rover will ask the browser to open.
    Url(String),
    /// A search URL built from the configured template.
    Search { query: String, url: String },
}

/// Schemes Rover is willing to hand to the browser from the address bar.
const ALLOWED_SCHEMES: &[&str] = &["http", "https", "file", "about", "data"];

/// Resolve user input into a navigation URL.
pub fn resolve_location(input: &str, search_template: &str) -> Result<Location, RoverError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(RoverError::InvalidInput("enter a URL or a search".into()));
    }
    if let Some((scheme, _)) = input.split_once(':') {
        let scheme = scheme.to_ascii_lowercase();
        if scheme == "javascript" || scheme == "vbscript" {
            return Err(RoverError::Navigation(
                "Rover will not navigate to a script URL".into(),
            ));
        }
    }
    if let Some(query) = input.strip_prefix('?') {
        return search(query, search_template);
    }
    if let Some(url) = explicit_url(input)? {
        return Ok(Location::Url(url));
    }
    if looks_like_host(input) {
        return Ok(Location::Url(format!("https://{input}")));
    }
    search(input, search_template)
}

fn search(query: &str, template: &str) -> Result<Location, RoverError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(RoverError::InvalidInput("the search is empty".into()));
    }
    if !template.contains("{query}") {
        return Err(RoverError::InvalidInput(
            "the search URL template must contain {query}".into(),
        ));
    }
    let url = template.replace("{query}", &urlencoding::encode(query));
    validate_navigation_url(&url)?;
    Ok(Location::Search {
        query: query.to_string(),
        url,
    })
}

fn explicit_url(input: &str) -> Result<Option<String>, RoverError> {
    let Some(scheme) = input.split_once("://").map(|(scheme, _)| scheme) else {
        if let Some(rest) = input.strip_prefix("about:") {
            if rest
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
            {
                return Ok(Some(format!("about:{rest}")));
            }
            return Err(RoverError::Navigation("unsupported about: page".into()));
        }
        return Ok(None);
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme == "javascript" || scheme == "vbscript" {
        return Err(RoverError::Navigation(
            "Rover will not navigate to a script URL".into(),
        ));
    }
    if !ALLOWED_SCHEMES.contains(&scheme.as_str()) {
        return Err(RoverError::Navigation(format!(
            "Rover will not open {scheme} URLs from the address bar"
        )));
    }
    validate_navigation_url(input)?;
    Ok(Some(input.to_string()))
}

fn looks_like_host(input: &str) -> bool {
    if input.contains([' ', '\t']) {
        return false;
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or(input);
    let host = host.split('@').next_back().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.contains('.')
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
}

/// Validate a URL before it is stored or sent to the browser.
pub fn validate_navigation_url(url: &str) -> Result<(), RoverError> {
    let url = bounded_text("URL", url, MAX_URL_LEN)?;
    if url.starts_with("about:") {
        return Ok(());
    }
    let parsed =
        url::Url::parse(&url).map_err(|_| RoverError::Navigation("the URL is invalid".into()))?;
    let scheme = parsed.scheme();
    if scheme == "javascript" || scheme == "vbscript" {
        return Err(RoverError::Navigation(
            "Rover will not navigate to a script URL".into(),
        ));
    }
    if !ALLOWED_SCHEMES.contains(&scheme) && scheme != "rover" {
        return Err(RoverError::Navigation(format!(
            "unsupported URL scheme {scheme}"
        )));
    }
    Ok(())
}

/// Internal Rover pages are rendered locally and are never sent to the browser.
pub fn is_internal(url: &str) -> bool {
    url.starts_with("rover://")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const TEMPLATE: &str = "https://search.example/?q={query}";

    #[test]
    fn classifies_urls_and_searches() {
        assert_eq!(
            resolve_location("example.com", TEMPLATE).unwrap(),
            Location::Url("https://example.com".into())
        );
        assert_eq!(
            resolve_location("https://example.com/a", TEMPLATE).unwrap(),
            Location::Url("https://example.com/a".into())
        );
        assert_eq!(
            resolve_location("localhost:8080", TEMPLATE).unwrap(),
            Location::Url("https://localhost:8080".into())
        );
        match resolve_location("rust tutorials", TEMPLATE).unwrap() {
            Location::Search { query, url } => {
                assert_eq!(query, "rust tutorials");
                assert_eq!(url, "https://search.example/?q=rust%20tutorials");
            }
            Location::Url(_) => panic!("expected a search"),
        }
    }

    #[test]
    fn rejects_script_urls() {
        assert!(resolve_location("javascript:alert(1)", TEMPLATE).is_err());
    }

    #[test]
    fn requires_a_query_placeholder() {
        assert!(resolve_location("news", "https://search.example/").is_err());
    }
}
