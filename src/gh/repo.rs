//! Repositories: listing, searching, creating, cloning and forking
//! (`gh repo …`, `gh search repos`).

use std::fmt;

use serde::Deserialize;

use super::GhCommand;

/// Fields requested from `gh repo list --json`; must match [`Repository`].
const REPO_JSON_FIELDS: &str = "nameWithOwner,description,visibility,isFork,isArchived,primaryLanguage,stargazerCount,updatedAt,url";

/// Fields requested from `gh search repos --json`; must match [`SearchResult`].
const SEARCH_JSON_FIELDS: &str = "fullName,description,language,stargazersCount,url";

/// A repository as reported by `gh repo list --json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    /// `OWNER/NAME`.
    pub name_with_owner: String,
    /// The description, possibly empty.
    #[serde(default)]
    pub description: String,
    /// `PUBLIC`, `PRIVATE` or `INTERNAL`.
    pub visibility: String,
    /// Whether this is a fork.
    pub is_fork: bool,
    /// Whether the repository is archived.
    pub is_archived: bool,
    /// The main language, if GitHub detected one.
    pub primary_language: Option<Language>,
    /// How many stars it has.
    pub stargazer_count: u64,
    /// When it last changed (RFC 3339).
    pub updated_at: String,
    /// Its web address.
    pub url: String,
}

/// A programming language in `gh` JSON output.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Language {
    /// The language's name.
    pub name: String,
}

impl Repository {
    /// The repository name without its owner.
    pub fn name(&self) -> &str {
        repo_name(&self.name_with_owner)
    }

    /// The main language, or an empty string.
    pub fn language(&self) -> &str {
        self.primary_language
            .as_ref()
            .map_or("", |l| l.name.as_str())
    }
}

/// `owner/name — description`, as shown in pickers.
impl fmt::Display for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name_with_owner)?;
        if self.visibility != "PUBLIC" {
            write!(f, " [{}]", self.visibility.to_lowercase())?;
        }
        if !self.description.is_empty() {
            write!(f, " — {}", self.description)?;
        }
        Ok(())
    }
}

/// A repository found by `gh search repos`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    /// `OWNER/NAME`.
    pub full_name: String,
    /// The description, possibly empty.
    #[serde(default)]
    pub description: String,
    /// The main language, possibly empty.
    #[serde(default)]
    pub language: String,
    /// How many stars it has.
    pub stargazers_count: u64,
    /// Its web address.
    pub url: String,
}

/// `owner/name ★ 1.2k — description`, as shown in pickers.
impl fmt::Display for SearchResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ★ {}",
            self.full_name,
            compact_count(self.stargazers_count)
        )?;
        if !self.description.is_empty() {
            write!(f, " — {}", self.description)?;
        }
        Ok(())
    }
}

/// Which of your repositories to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum RepoFilter {
    /// Everything except archived repositories.
    #[default]
    All,
    /// Repositories you created (not forks).
    Sources,
    /// Your forks.
    Forks,
}

impl RepoFilter {
    /// Every filter, in the order the TUI cycles through them.
    pub const ALL: [Self; 3] = [Self::All, Self::Sources, Self::Forks];

    /// A label for menus and tabs.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Sources => "Sources",
            Self::Forks => "Forks",
        }
    }

    /// The filter after this one, wrapping around.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Sources,
            Self::Sources => Self::Forks,
            Self::Forks => Self::All,
        }
    }
}

/// Who can see a repository.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Visibility {
    /// Only you and people you add.
    #[default]
    Private,
    /// Everyone.
    Public,
    /// Members of your organization (GitHub Enterprise).
    Internal,
}

impl Visibility {
    /// The choices offered when creating a repository.
    pub const CHOICES: [Self; 2] = [Self::Private, Self::Public];

    fn flag(self) -> &'static str {
        match self {
            Self::Private => "--private",
            Self::Public => "--public",
            Self::Internal => "--internal",
        }
    }
}

impl fmt::Display for Visibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Private => "Private — only you and people you invite",
            Self::Public => "Public — anyone can see it",
            Self::Internal => "Internal — members of your enterprise",
        })
    }
}

/// Everything needed to create a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewRepository {
    /// `NAME`, or `OWNER/NAME` to create it in an organization.
    pub name: String,
    /// Who can see it.
    pub visibility: Visibility,
    /// The description (may be empty).
    pub description: String,
    /// What goes into it.
    pub contents: Contents,
}

/// How a new repository gets its first contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Contents {
    /// Push an existing local repository (`--source --push`).
    Publish {
        /// The local repository's path.
        source: String,
    },
    /// Start empty, optionally with generated files.
    Empty {
        /// Add a README.
        readme: bool,
        /// A `.gitignore` template name, e.g. `Rust`.
        gitignore: Option<String>,
        /// A license key, e.g. `mit`.
        license: Option<String>,
        /// Clone it into the current directory afterwards.
        clone: bool,
    },
}

impl Default for Contents {
    fn default() -> Self {
        Self::Empty {
            readme: true,
            gitignore: None,
            license: None,
            clone: false,
        }
    }
}

/// `gh repo list` for your repositories (or `owner`'s), returning JSON.
pub fn list(owner: Option<&str>, filter: RepoFilter, limit: u32) -> GhCommand {
    let mut cmd = GhCommand::new(["repo", "list"]);
    if let Some(owner) = owner {
        cmd = cmd.arg(owner);
    }
    let cmd = cmd
        .flag("--limit", limit.to_string())
        .arg("--no-archived")
        .flag("--json", REPO_JSON_FIELDS);
    match filter {
        RepoFilter::All => cmd,
        RepoFilter::Sources => cmd.arg("--source"),
        RepoFilter::Forks => cmd.arg("--fork"),
    }
}

/// `gh search repos <query>`, most-starred first, returning JSON.
pub fn search(query: &str, limit: u32) -> GhCommand {
    GhCommand::new(["search", "repos"])
        .arg(query)
        .flag("--sort", "stars")
        .flag("--limit", limit.to_string())
        .flag("--json", SEARCH_JSON_FIELDS)
}

/// `gh repo create` with every choice given up front, so `gh` never prompts.
pub fn create(repo: &NewRepository) -> GhCommand {
    let mut cmd = GhCommand::new(["repo", "create"])
        .arg(&repo.name)
        .arg(repo.visibility.flag());
    if !repo.description.is_empty() {
        cmd = cmd.flag("--description", &repo.description);
    }
    match &repo.contents {
        Contents::Publish { source } => cmd
            .flag("--source", source)
            .flag("--remote", "origin")
            .arg("--push"),
        Contents::Empty {
            readme,
            gitignore,
            license,
            clone,
        } => {
            cmd = cmd.switch("--add-readme", *readme);
            if let Some(template) = gitignore {
                cmd = cmd.flag("--gitignore", template);
            }
            if let Some(license) = license {
                cmd = cmd.flag("--license", license);
            }
            cmd.switch("--clone", *clone)
        }
    }
}

/// `gh repo clone <repo> [dir]`.
pub fn clone(repo: &str, dir: Option<&str>) -> GhCommand {
    let cmd = GhCommand::new(["repo", "clone"]).arg(repo);
    match dir {
        Some(dir) => cmd.arg(dir),
        None => cmd,
    }
}

/// `gh repo fork`: of `repo`, or (with `None`) of the current repository,
/// adding a remote for the fork.
pub fn fork(repo: Option<&str>, clone: bool) -> GhCommand {
    match repo {
        Some(repo) => GhCommand::new(["repo", "fork"])
            .arg(repo)
            .arg(format!("--clone={clone}")),
        None => GhCommand::new(["repo", "fork"]).arg("--remote"),
    }
}

/// `gh repo view [repo]`, in the terminal or (with `web`) in the browser.
pub fn view(repo: Option<&str>, web: bool) -> GhCommand {
    let mut cmd = GhCommand::new(["repo", "view"]);
    if let Some(repo) = repo {
        cmd = cmd.arg(repo);
    }
    cmd.switch("--web", web)
}

/// `gh repo gitignore list`: one template name per line.
pub fn gitignore_templates() -> GhCommand {
    GhCommand::new(["repo", "gitignore", "list"])
}

/// `gh api gitignore/templates/<name>`: the template's contents.
pub fn gitignore_template(name: &str) -> GhCommand {
    GhCommand::new(["api", &format!("gitignore/templates/{name}")]).flag("--jq", ".source")
}

/// `gh repo license list`: `key<TAB>SPDX<TAB>name` lines.
pub fn licenses() -> GhCommand {
    GhCommand::new(["repo", "license", "list"])
}

/// An open source license `gh` can add to a new repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct License {
    /// The key `gh repo create --license` takes, e.g. `mit`.
    pub key: String,
    /// The full name, e.g. `MIT License`.
    pub name: String,
}

impl fmt::Display for License {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

/// Parses `gh repo license list` output.
pub fn parse_licenses(output: &str) -> Vec<License> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let key = fields.next()?.trim();
            let name = fields.nth(1)?.trim();
            (!key.is_empty()).then(|| License {
                key: key.to_owned(),
                name: name.to_owned(),
            })
        })
        .collect()
}

/// `OWNER/NAME` from `OWNER/NAME` or a GitHub URL (https or ssh, with or
/// without `.git`), or `None` if it is neither.
pub fn normalize(input: &str) -> Option<String> {
    let input = input.trim().trim_end_matches('/');
    let input = input.strip_suffix(".git").unwrap_or(input);
    let path = [
        "https://github.com/",
        "http://github.com/",
        "git@github.com:",
        "github.com/",
    ]
    .iter()
    .find_map(|prefix| input.strip_prefix(prefix))
    .unwrap_or(input);
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (valid(owner) && valid(name)).then(|| format!("{owner}/{name}"))
}

/// The part of `owner/name` after the slash.
pub fn repo_name(name_with_owner: &str) -> &str {
    name_with_owner
        .rsplit_once('/')
        .map_or(name_with_owner, |(_, name)| name)
}

/// Turns a folder name into a valid repository name: GitHub allows only
/// letters, digits, `-`, `_` and `.`, so everything else becomes `-`.
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    cleaned.trim_matches('-').to_owned()
}

/// Whether `name` is a valid repository name.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// `1234` → `1.2k`, `23489` → `23k`.
fn compact_count(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..10_000 => format!("{}.{}k", count / 1_000, count % 1_000 / 100),
        _ => format!("{}k", count / 1_000),
    }
}

#[cfg(test)]
mod normalize_tests {
    use super::normalize;
    use pretty_assertions::assert_eq;

    #[test]
    fn url_should_become_owner_and_name() {
        assert_eq!(
            normalize("https://github.com/cli/cli/tree/trunk").as_deref(),
            Some("cli/cli")
        );
    }

    #[test]
    fn ssh_url_should_drop_git_suffix() {
        assert_eq!(
            normalize("git@github.com:cli/cli.git").as_deref(),
            Some("cli/cli")
        );
    }

    #[test]
    fn bare_name_should_be_rejected() {
        assert_eq!(normalize("cli"), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn repos() -> Vec<Repository> {
        serde_json::from_str(include_str!("../../tests/fixtures/repo_list.json")).unwrap()
    }

    #[test]
    fn repositories_should_parse_gh_json() {
        assert_eq!(repos()[1].language(), "");
    }

    #[test]
    fn name_should_drop_the_owner() {
        assert_eq!(repos()[0].name(), "super-git-cli");
    }

    #[test]
    fn display_should_mark_private_repositories() {
        assert_eq!(repos()[1].to_string(), "alice/dotfiles [private]");
    }

    #[test]
    fn list_forks_should_add_fork_flag() {
        assert!(
            list(None, RepoFilter::Forks, 30)
                .to_string()
                .ends_with("--fork")
        );
    }

    #[test]
    fn create_publish_should_push_the_source() {
        let repo = NewRepository {
            name: "my-app".into(),
            visibility: Visibility::Private,
            description: "My app".into(),
            contents: Contents::Publish { source: ".".into() },
        };
        assert_eq!(
            create(&repo).to_string(),
            "gh repo create my-app --private --description 'My app' --source . --remote origin --push"
        );
    }

    #[test]
    fn create_empty_should_add_templates() {
        let repo = NewRepository {
            name: "org/tool".into(),
            visibility: Visibility::Public,
            description: String::new(),
            contents: Contents::Empty {
                readme: true,
                gitignore: Some("Rust".into()),
                license: Some("mit".into()),
                clone: true,
            },
        };
        assert_eq!(
            create(&repo).to_string(),
            "gh repo create org/tool --public --add-readme --gitignore Rust --license mit --clone"
        );
    }

    #[test]
    fn fork_without_repo_should_fork_current_and_add_remote() {
        assert_eq!(fork(None, false).to_string(), "gh repo fork --remote");
    }

    #[test]
    fn fork_with_repo_should_say_whether_to_clone() {
        assert_eq!(
            fork(Some("o/r"), true).to_string(),
            "gh repo fork o/r --clone=true"
        );
    }

    #[test]
    fn parse_licenses_should_read_key_and_name() {
        let licenses =
            parse_licenses("mit\tMIT\tMIT License\napache-2.0\tApache-2.0\tApache License 2.0\n");
        assert_eq!(
            licenses[0],
            License {
                key: "mit".into(),
                name: "MIT License".into()
            }
        );
    }

    #[test]
    fn sanitize_name_should_replace_spaces_and_symbols() {
        assert_eq!(sanitize_name(" My Cool App! "), "My-Cool-App");
    }

    #[test]
    fn is_valid_name_should_reject_spaces() {
        assert!(!is_valid_name("my app"));
    }

    #[test]
    fn compact_count_should_abbreviate_thousands() {
        assert_eq!(compact_count(23_489), "23k");
    }
}
