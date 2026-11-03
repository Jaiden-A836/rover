//! Dedicated browser profiles.
//!
//! Rover launches browsers with a profile it owns. It does not attach to a
//! browser that is already running with the user's everyday profile.

use crate::browser::types::BrowserRecord;
use crate::error::RoverError;
use crate::security::validate_profile_dir;
use std::fs;
use std::path::{Path, PathBuf};

/// Resolve the profile directory for a session.
pub fn profile_dir(
    data_dir: &Path,
    browser: &BrowserRecord,
    private_session: bool,
) -> Result<PathBuf, RoverError> {
    if private_session {
        let path = std::env::temp_dir().join(format!(
            "rover-private-{}-{}",
            sanitize(&browser.id),
            uuid::Uuid::new_v4()
        ));
        validate_profile_dir(&path)?;
        fs::create_dir_all(&path)?;
        return Ok(path);
    }
    if let Some(configured) = &browser.profile_dir {
        validate_profile_dir(configured)?;
        fs::create_dir_all(configured)?;
        return Ok(configured.clone());
    }
    let path = data_dir.join("profiles").join(sanitize(&browser.id));
    validate_profile_dir(&path)?;
    fs::create_dir_all(&path)?;
    Ok(path)
}

/// Delete a private profile that lives under the system temp directory.
pub fn remove_private_profile(path: &Path) -> Result<(), RoverError> {
    let temp = std::env::temp_dir()
        .canonicalize()
        .map_err(|err| RoverError::Storage(format!("temp directory: {err}")))?;
    let path = path
        .canonicalize()
        .map_err(|err| RoverError::Storage(format!("profile directory: {err}")))?;
    if !path.starts_with(&temp) || path == temp {
        return Err(RoverError::Storage(
            "refusing to delete a profile outside the temp directory".into(),
        ));
    }
    fs::remove_dir_all(path)?;
    Ok(())
}

fn sanitize(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty()
        || cleaned.contains("..")
        || cleaned.chars().all(|ch| ch == '-' || ch == '.')
    {
        "browser".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_path_components() {
        assert_eq!(sanitize(".."), "browser");
        assert_eq!(sanitize("../chrome"), "---chrome");
        assert_eq!(sanitize("brave"), "brave");
    }
}
