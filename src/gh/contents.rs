//! Browsing a repository's files on GitHub without cloning it
//! (`gh api repos/OWNER/NAME/contents/…`).

use serde::Deserialize;

use super::GhCommand;

/// One file or folder in a repository listing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    /// The file or folder name.
    pub name: String,
    /// The path from the repository root.
    pub path: String,
    /// What it is.
    #[serde(rename = "type")]
    pub kind: EntryKind,
    /// Size in bytes (0 for folders).
    #[serde(default)]
    pub size: u64,
}

impl Entry {
    /// Whether this is a folder that can be opened.
    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Dir
    }
}

/// What a listed entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    /// A folder.
    Dir,
    /// A regular file.
    File,
    /// A symbolic link.
    Symlink,
    /// A git submodule (another repository).
    Submodule,
}

/// Folders (and submodules, as GitHub shows them) first, then files, each
/// sorted by name ignoring case.
pub fn sort_entries(entries: &mut [Entry]) {
    let is_file = |e: &Entry| matches!(e.kind, EntryKind::File | EntryKind::Symlink);
    entries.sort_by(|a, b| {
        is_file(a)
            .cmp(&is_file(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// `gh api repos/REPO/contents/PATH?ref=BRANCH`: a folder's entries as JSON.
pub fn list(repo: &str, path: &str, branch: &str) -> GhCommand {
    GhCommand::new(["api", &contents_url(repo, path, branch)])
}

/// The same endpoint asking for a file's raw bytes instead of JSON.
pub fn raw(repo: &str, path: &str, branch: &str) -> GhCommand {
    GhCommand::new(["api", &contents_url(repo, path, branch)])
        .flag("--header", "Accept: application/vnd.github.raw")
}

/// `gh api repos/REPO`, for the default branch.
pub fn repository(repo: &str) -> GhCommand {
    GhCommand::new(["api", &format!("repos/{repo}")])
}

/// `gh api repos/REPO/branches`, one name per line.
pub fn branches(repo: &str) -> GhCommand {
    GhCommand::new(["api", &format!("repos/{repo}/branches"), "--paginate"])
        .flag("--jq", ".[].name")
}

/// `gh browse PATH --branch BRANCH --repo REPO`: opens a file or folder on GitHub.
pub fn open_in_browser(repo: &str, path: &str, branch: &str) -> GhCommand {
    let cmd = GhCommand::new(["browse"]);
    let cmd = if path.is_empty() { cmd } else { cmd.arg(path) };
    cmd.flag("--branch", branch).flag("--repo", repo)
}

fn contents_url(repo: &str, path: &str, branch: &str) -> String {
    format!(
        "repos/{repo}/contents/{}?ref={}",
        encode(path, true),
        encode(branch, false)
    )
}

/// Percent-encodes `s` for a URL, keeping `/` when `keep_slash` (paths).
fn encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || (keep_slash && byte == b'/');
        if keep {
            out.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

/// Whether `bytes` look like a binary file rather than text.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|&b| b == 0)
}

/// The parent of `path` (`""` for the root).
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn entries() -> Vec<Entry> {
        serde_json::from_str(include_str!("../../tests/fixtures/contents.json")).unwrap()
    }

    #[test]
    fn sort_should_put_folders_first() {
        let mut entries = entries();
        sort_entries(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [".github", "src", "vendor", "Cargo.toml", "README.md"]
        );
    }

    #[test]
    fn submodule_should_parse() {
        let vendor = entries().into_iter().find(|e| e.name == "vendor").unwrap();
        assert_eq!(vendor.kind, EntryKind::Submodule);
    }

    #[test]
    fn list_should_encode_spaces_but_keep_slashes() {
        assert_eq!(
            list("o/r", "docs/my notes", "feat/x").to_string(),
            "gh api 'repos/o/r/contents/docs/my%20notes?ref=feat%2Fx'"
        );
    }

    #[test]
    fn root_listing_should_have_an_empty_path() {
        assert_eq!(
            list("o/r", "", "main").to_string(),
            "gh api 'repos/o/r/contents/?ref=main'"
        );
    }

    #[test]
    fn open_should_pass_path_branch_and_repo() {
        assert_eq!(
            open_in_browser("o/r", "src/main.rs", "dev").to_string(),
            "gh browse src/main.rs --branch dev --repo o/r"
        );
    }

    #[test]
    fn parent_of_nested_path_should_drop_last_part() {
        assert_eq!(parent("src/tui/app.rs"), "src/tui");
    }

    #[test]
    fn parent_of_top_level_path_should_be_root() {
        assert_eq!(parent("README.md"), "");
    }

    #[test]
    fn nul_byte_should_mean_binary() {
        assert!(is_binary(b"PNG\0\x01"));
    }
}
