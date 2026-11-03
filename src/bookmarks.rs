//! Local bookmarks.
//!
//! Bookmarks stay in Rover's data directory. They are not uploaded and they
//! are not stored in the browser profile unless the user imports a backup
//! somewhere else themselves.

use crate::error::RoverError;
use crate::navigation::validate_navigation_url;
use crate::security::{MAX_TEXT_LEN, bounded_text};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A folder or a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkNode {
    /// Stable id.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Present for links and absent for folders.
    pub url: Option<String>,
    /// Folder contents. Links must leave this empty.
    #[serde(default)]
    pub children: Vec<BookmarkNode>,
}

impl BookmarkNode {
    /// Whether this node is a folder.
    pub fn is_folder(&self) -> bool {
        self.url.is_none()
    }
}

/// A link as shown in a flattened list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkRef {
    /// Node id.
    pub id: String,
    /// Title.
    pub title: String,
    /// URL, when this row is a link.
    pub url: Option<String>,
    /// Folder depth, starting at 0.
    pub depth: usize,
    /// Whether the row is a folder.
    pub folder: bool,
}

/// The bookmark tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkStore {
    /// Top-level folders and links.
    pub roots: Vec<BookmarkNode>,
}

impl Default for BookmarkStore {
    fn default() -> Self {
        Self {
            roots: vec![BookmarkNode {
                id: "bookmarks".into(),
                title: "Bookmarks".into(),
                url: None,
                children: Vec::new(),
            }],
        }
    }
}

impl BookmarkStore {
    /// Add a link under a folder. `None` uses the first folder.
    pub fn add_link(
        &mut self,
        folder_id: Option<&str>,
        title: &str,
        url: &str,
    ) -> Result<String, RoverError> {
        validate_navigation_url(url)?;
        let title = bounded_text("bookmark title", title, MAX_TEXT_LEN)?;
        let node = BookmarkNode {
            id: Uuid::new_v4().to_string(),
            title,
            url: Some(url.to_string()),
            children: Vec::new(),
        };
        let id = node.id.clone();
        let folder = folder_id.unwrap_or("bookmarks");
        if !insert_child(&mut self.roots, folder, node) {
            return Err(RoverError::InvalidInput(
                "bookmark folder was not found".into(),
            ));
        }
        Ok(id)
    }

    /// Add a folder under another folder, or at the root when `parent` is `None`.
    pub fn add_folder(&mut self, parent: Option<&str>, title: &str) -> Result<String, RoverError> {
        let title = bounded_text("folder title", title, MAX_TEXT_LEN)?;
        let node = BookmarkNode {
            id: Uuid::new_v4().to_string(),
            title,
            url: None,
            children: Vec::new(),
        };
        let id = node.id.clone();
        match parent {
            Some(parent) => {
                if !insert_child(&mut self.roots, parent, node) {
                    return Err(RoverError::InvalidInput(
                        "parent folder was not found".into(),
                    ));
                }
            }
            None => self.roots.push(node),
        }
        Ok(id)
    }

    /// Remove a node by id. The root `bookmarks` folder cannot be removed.
    pub fn remove(&mut self, id: &str) -> bool {
        if id == "bookmarks" {
            return false;
        }
        remove_node(&mut self.roots, id)
    }

    /// Change a node's title.
    pub fn rename(&mut self, id: &str, title: &str) -> Result<bool, RoverError> {
        let title = bounded_text("title", title, MAX_TEXT_LEN)?;
        Ok(rename_node(&mut self.roots, id, title))
    }

    /// Change a link URL.
    pub fn set_url(&mut self, id: &str, url: &str) -> Result<bool, RoverError> {
        validate_navigation_url(url)?;
        Ok(set_url(&mut self.roots, id, url))
    }

    /// Flatten the tree for display.
    pub fn list(&self) -> Vec<BookmarkRef> {
        let mut out = Vec::new();
        flatten(&self.roots, 0, &mut out);
        out
    }

    /// Case-insensitive title or URL search.
    pub fn search(&self, query: &str) -> Vec<BookmarkRef> {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return self.list();
        }
        self.list()
            .into_iter()
            .filter(|item| {
                item.title.to_ascii_lowercase().contains(&query)
                    || item
                        .url
                        .as_ref()
                        .is_some_and(|url| url.to_ascii_lowercase().contains(&query))
            })
            .collect()
    }

    /// Reject trees that do not match the bookmark rules.
    pub fn validate(&self) -> Result<(), RoverError> {
        fn walk(nodes: &[BookmarkNode]) -> Result<(), RoverError> {
            for node in nodes {
                if node.title.trim().is_empty() || node.title.chars().count() > MAX_TEXT_LEN {
                    return Err(RoverError::InvalidBackup(
                        "a bookmark title is empty or too long".into(),
                    ));
                }
                match &node.url {
                    Some(url) => {
                        if !node.children.is_empty() {
                            return Err(RoverError::InvalidBackup(
                                "a bookmark link cannot contain children".into(),
                            ));
                        }
                        validate_navigation_url(url).map_err(|err| {
                            RoverError::InvalidBackup(format!("bookmark URL: {err}"))
                        })?;
                    }
                    None => walk(&node.children)?,
                }
            }
            Ok(())
        }
        walk(&self.roots)
    }
}

fn insert_child(nodes: &mut [BookmarkNode], folder_id: &str, child: BookmarkNode) -> bool {
    for node in nodes {
        if node.id == folder_id && node.is_folder() {
            node.children.push(child);
            return true;
        }
        if node.is_folder() && insert_child(&mut node.children, folder_id, child.clone()) {
            return true;
        }
    }
    false
}

fn remove_node(nodes: &mut Vec<BookmarkNode>, id: &str) -> bool {
    let before = nodes.len();
    nodes.retain(|node| node.id != id);
    if nodes.len() != before {
        return true;
    }
    for node in nodes {
        if remove_node(&mut node.children, id) {
            return true;
        }
    }
    false
}

fn rename_node(nodes: &mut [BookmarkNode], id: &str, title: String) -> bool {
    for node in nodes {
        if node.id == id {
            node.title = title;
            return true;
        }
        if rename_node(&mut node.children, id, title.clone()) {
            return true;
        }
    }
    false
}

fn set_url(nodes: &mut [BookmarkNode], id: &str, url: &str) -> bool {
    for node in nodes {
        if node.id == id {
            if node.url.is_none() {
                return false;
            }
            node.url = Some(url.to_string());
            return true;
        }
        if set_url(&mut node.children, id, url) {
            return true;
        }
    }
    false
}

fn flatten(nodes: &[BookmarkNode], depth: usize, out: &mut Vec<BookmarkRef>) {
    for node in nodes {
        out.push(BookmarkRef {
            id: node.id.clone(),
            title: node.title.clone(),
            url: node.url.clone(),
            depth,
            folder: node.is_folder(),
        });
        if node.is_folder() {
            flatten(&node.children, depth + 1, out);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn adds_finds_and_removes_links() {
        let mut store = BookmarkStore::default();
        let id = store
            .add_link(None, "Example", "https://example.com")
            .unwrap();
        assert_eq!(store.search("exam").len(), 1);
        store.rename(&id, "Example site").unwrap();
        store.set_url(&id, "https://example.com/docs").unwrap();
        assert!(store.remove(&id));
        assert!(store.search("example").is_empty());
    }

    #[test]
    fn keeps_the_root_folder() {
        let mut store = BookmarkStore::default();
        assert!(!store.remove("bookmarks"));
    }
}
