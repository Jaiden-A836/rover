# Rover backup schema

A backup is one JSON document. The current schema is `rover.backup`, version `1`.

Rover writes the file from Settings → Export. The document contains Rover's data, not the browser profile. Profiles can hold cookies and site storage, and they stay in the data directory.

## Document

| Field | Type | Required | Meaning |
| --- | --- | --- | --- |
| `schema` | string | yes | Must be `rover.backup`. |
| `version` | number | yes | Must be `1`. |
| `exported_at` | string | yes | UTC timestamp. |
| `settings` | object | no | Settings document. |
| `bookmarks` | object | no | Bookmark tree. |
| `history` | object | no | Visit list, newest first. |
| `downloads` | object | no | Download metadata. The files are not embedded. |
| `browsers` | array | no | Manual browser records and profile overrides. |
| `session` | object | no | Saved tab URLs. |

An export includes only the categories that were requested. An import of a category that is missing from the file fails before any current file is replaced.

## Validation

- The file must be at most 32 MiB.
- `schema` and `version` must match this document.
- A bookmark link needs an `http`, `https`, `file`, `about`, or `data` URL and cannot contain children.
- A bookmark folder has no URL.
- History is capped at 5,000 entries. A URL is at most 8,192 characters and a title at most 2,048.
- A settings search template must contain the literal `{query}`.
- Control characters in imported text are stripped when the same text later passes through page or bookmark validation.

## Import safety

Import copies the current JSON files to `backups/pre-import-<timestamp>/` inside the data directory. The copy runs before any replacement. A failed copy aborts the import. Rover asks for the typed confirmation `import` in the settings screen.

## Example

```json
{
  "schema": "rover.backup",
  "version": 1,
  "exported_at": "2026-11-03T21:00:00Z",
  "settings": {
    "version": 1,
    "general": {
      "search_name": "DuckDuckGo",
      "search_template": "https://duckduckgo.com/?q={query}",
      "homepage": "rover://welcome",
      "startup": "homepage",
      "default_browser_id": "brave"
    },
    "browser": {
      "headless": true,
      "download_dir": null
    },
    "privacy": {
      "history_enabled": true,
      "history_retention_days": 90,
      "clear_cookies_on_exit": false,
      "block_third_party_cookies": false,
      "private_session": false
    },
    "interface": {
      "theme": "forge",
      "density": "comfortable",
      "sidebar": "hidden"
    }
  },
  "bookmarks": {
    "roots": [
      {
        "id": "bookmarks",
        "title": "Bookmarks",
        "url": null,
        "children": []
      }
    ]
  }
}
```
