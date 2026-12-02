//! The local repository, read and changed through the `git` CLI: working
//! tree status, branches, commits and stashes, for the dashboard's Local
//! section.
//!
//! git never gets the terminal: it can't open an editor (`GIT_EDITOR=true`
//! keeps the default message) or ask for a password (`GIT_TERMINAL_PROMPT=0`
//! makes it fail instead), so the dashboard stays on screen.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Separates fields in git's formatted output.
const SEP: char = '\u{1f}';

/// How many commits the Commits panel lists.
pub const COMMIT_LIMIT: usize = 300;

/// A repository on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Git {
    /// Its top-level folder.
    pub root: PathBuf,
}

impl Git {
    /// The repository containing `dir`, if there is one.
    pub fn open(dir: &Path) -> Option<Self> {
        let out = Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .current_dir(dir)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| Self {
            root: PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()),
        })
    }

    /// The folder's name, for titles.
    pub fn name(&self) -> String {
        self.root.file_name().map_or_else(
            || self.root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    /// Runs `git args…` and returns its stdout, or git's error message.
    ///
    /// # Errors
    /// Fails with git's message (or a description) if it exits unsuccessfully.
    pub fn run<S: AsRef<str>>(&self, args: &[S]) -> Result<String, String> {
        let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
        let out = Command::new("git")
            .args(&args)
            .current_dir(&self.root)
            .env("GIT_EDITOR", "true")
            .env("GIT_SEQUENCE_EDITOR", "true")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .output()
            .map_err(|err| format!("Couldn't run git: {err}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if out.status.success() {
            Ok(stdout)
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let message = [stderr.trim(), stdout.trim()]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or("failed")
                .to_owned();
            Err(format!("git {}: {message}", args.first().unwrap_or(&"")))
        }
    }

    /// Like [`Git::run`], but a diff's "differences found" exit code (1)
    /// counts as success.
    fn diff<S: AsRef<str>>(&self, args: &[S]) -> String {
        let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
        Command::new("git")
            .args(&args)
            .current_dir(&self.root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default()
    }

    /// Everything the Local section shows.
    ///
    /// # Errors
    /// Fails if `git status` fails.
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        let mut status = parse_status(&self.run(&[
            "status",
            "--porcelain=v1",
            "--branch",
            "-z",
            "--untracked-files=all",
        ])?);
        status.operation = self.operation();
        let branches = self
            .run(&[
                "for-each-ref",
                "--sort=-committerdate",
                "refs/heads",
                "--format=%(HEAD)%1f%(refname:short)%1f%(upstream:short)%1f%(upstream:track)%1f%(committerdate:unix)%1f%(contents:subject)",
            ])
            .map(|out| parse_branches(&out))
            .unwrap_or_default();
        let limit = COMMIT_LIMIT.to_string();
        let mut commits = self
            .run(&[
                "log",
                "-n",
                &limit,
                "--format=%H%x1f%h%x1f%an%x1f%at%x1f%D%x1f%s",
            ])
            .map(|out| parse_commits(&out))
            .unwrap_or_default();
        if let Ok(unpushed) = self.run(&["rev-list", "-n", &limit, "HEAD", "--not", "--remotes"]) {
            for commit in &mut commits {
                commit.pushed = !unpushed.lines().any(|h| h == commit.hash);
            }
        }
        let stashes = self
            .run(&["stash", "list", "--format=%gd%x1f%ct%x1f%gs"])
            .map(|out| parse_stashes(&out))
            .unwrap_or_default();
        let remotes = self
            .run(&["remote", "-v"])
            .map(|out| parse_remotes(&out))
            .unwrap_or_default();
        Ok(Snapshot {
            status,
            branches,
            commits,
            stashes,
            remotes,
        })
    }

    /// The colored diff of one changed file: staged changes, then unstaged.
    pub fn file_diff(&self, file: &FileStatus) -> String {
        if file.is_untracked() {
            return self.diff(&[
                "diff",
                "--color=always",
                "--no-index",
                "--",
                "/dev/null",
                &file.path,
            ]);
        }
        let mut out = String::new();
        if file.has_staged() {
            out.push_str(&self.diff(&["diff", "--color=always", "--cached", "--", &file.path]));
        }
        if file.has_unstaged() {
            out.push_str(&self.diff(&["diff", "--color=always", "--", &file.path]));
        }
        out
    }

    /// A rebase, merge, cherry-pick or revert that was started and not finished.
    pub fn operation(&self) -> Option<Operation> {
        let markers = [
            ("rebase-merge", Operation::Rebase),
            ("rebase-apply", Operation::Rebase),
            ("MERGE_HEAD", Operation::Merge),
            ("CHERRY_PICK_HEAD", Operation::CherryPick),
            ("REVERT_HEAD", Operation::Revert),
        ];
        markers.into_iter().find_map(|(marker, op)| {
            let path = self.run(&["rev-parse", "--git-path", marker]).ok()?;
            self.root.join(path.trim()).exists().then_some(op)
        })
    }
}

/// An unfinished multi-step operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// `git rebase`.
    Rebase,
    /// `git merge`.
    Merge,
    /// `git cherry-pick`.
    CherryPick,
    /// `git revert`.
    Revert,
}

impl Operation {
    /// The git command that continues or aborts it.
    pub fn command(self) -> &'static str {
        match self {
            Self::Rebase => "rebase",
            Self::Merge => "merge",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        }
    }
}

/// Everything the Local section shows, read in one go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Branch and working tree.
    pub status: Status,
    /// Local branches, most recently changed first.
    pub branches: Vec<Branch>,
    /// The current branch's commits, newest first.
    pub commits: Vec<Commit>,
    /// Stashed changes, newest first.
    pub stashes: Vec<Stash>,
    /// The remotes (`origin`, …); empty until published.
    pub remotes: Vec<Remote>,
}

/// The branch and working tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// The checked-out branch; `None` when HEAD is detached.
    pub branch: Option<String>,
    /// Its upstream, e.g. `origin/main`.
    pub upstream: Option<String>,
    /// Commits not pushed yet.
    pub ahead: u32,
    /// Commits not pulled yet.
    pub behind: u32,
    /// Whether the upstream branch was deleted.
    pub gone: bool,
    /// Changed files.
    pub files: Vec<FileStatus>,
    /// An unfinished rebase, merge, … .
    pub operation: Option<Operation>,
}

/// One changed file, as `git status` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    /// The index (staged) state: `M`, `A`, `D`, `R`, `?`, ` ` …
    pub staged: char,
    /// The working tree (unstaged) state.
    pub unstaged: char,
    /// The path from the repository root.
    pub path: String,
    /// The old path of a rename.
    pub from: Option<String>,
}

impl FileStatus {
    /// A new file git does not track yet.
    pub fn is_untracked(&self) -> bool {
        self.staged == '?'
    }

    /// Whether some of its changes are staged.
    pub fn has_staged(&self) -> bool {
        !matches!(self.staged, ' ' | '?') && !self.is_conflict()
    }

    /// Whether some of its changes are not staged.
    pub fn has_unstaged(&self) -> bool {
        self.unstaged != ' ' && !self.is_untracked()
    }

    /// Whether it has a merge conflict.
    pub fn is_conflict(&self) -> bool {
        matches!(
            (self.staged, self.unstaged),
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D')
        )
    }

    /// Whether everything in it is staged.
    pub fn fully_staged(&self) -> bool {
        self.has_staged() && !self.has_unstaged()
    }
}

/// A local branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// Its name.
    pub name: String,
    /// Whether it is checked out.
    pub current: bool,
    /// Its upstream, e.g. `origin/main` (empty if none).
    pub upstream: String,
    /// `[ahead 1, behind 2]`, `[gone]` or empty.
    pub track: String,
    /// When its last commit was made (Unix time).
    pub date: i64,
    /// Its last commit's subject.
    pub subject: String,
}

/// A commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// The full hash.
    pub hash: String,
    /// The abbreviated hash.
    pub short: String,
    /// The author's name.
    pub author: String,
    /// When it was made (Unix time).
    pub date: i64,
    /// Branches and tags pointing at it, e.g. `HEAD -> main, origin/main`.
    pub refs: String,
    /// The first line of its message.
    pub subject: String,
    /// Whether a remote has it.
    pub pushed: bool,
}

/// A remote repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// Its name, e.g. `origin`.
    pub name: String,
    /// Where it fetches from.
    pub url: String,
}

/// Parses `git remote -v`: one remote per name, with its fetch URL.
fn parse_remotes(out: &str) -> Vec<Remote> {
    let mut remotes: Vec<Remote> = Vec::new();
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(url)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !remotes.iter().any(|r| r.name == name) {
            remotes.push(Remote {
                name: name.to_owned(),
                url: url.to_owned(),
            });
        }
    }
    remotes
}

/// The SSH form of a GitHub HTTPS address:
/// `https://github.com/o/r` → `git@github.com:o/r.git`.
pub fn ssh_url(https: &str) -> Option<String> {
    let rest = https.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    Some(format!("git@{host}:{path}.git"))
}

/// A stash entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    /// Its name, e.g. `stash@{0}`.
    pub name: String,
    /// When it was made (Unix time).
    pub date: i64,
    /// Its message, e.g. `On main: wip`.
    pub message: String,
}

/// Parses `git status --porcelain=v1 --branch -z`.
fn parse_status(out: &str) -> Status {
    let mut status = Status::default();
    let mut entries = out.split('\0').filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        if let Some(header) = entry.strip_prefix("## ") {
            parse_branch_header(header, &mut status);
            continue;
        }
        let mut chars = entry.chars();
        let (Some(staged), Some(unstaged)) = (chars.next(), chars.next()) else {
            continue;
        };
        let path = entry.get(3..).unwrap_or_default().to_owned();
        let from = matches!(staged, 'R' | 'C')
            .then(|| entries.next().map(str::to_owned))
            .flatten();
        status.files.push(FileStatus {
            staged,
            unstaged,
            path,
            from,
        });
    }
    status
}

/// `main...origin/main [ahead 1, behind 2]`, `HEAD (no branch)`, or
/// `No commits yet on main`.
fn parse_branch_header(header: &str, status: &mut Status) {
    let header = header.strip_prefix("No commits yet on ").unwrap_or(header);
    if header.starts_with("HEAD (no branch)") {
        return;
    }
    let (names, track) = header.split_once(" [").unwrap_or((header, ""));
    let (branch, upstream) = names.split_once("...").unwrap_or((names, ""));
    status.branch = Some(branch.to_owned());
    status.upstream = (!upstream.is_empty()).then(|| upstream.to_owned());
    for part in track.trim_end_matches(']').split(", ") {
        if let Some(n) = part.strip_prefix("ahead ") {
            status.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            status.behind = n.parse().unwrap_or(0);
        } else if part == "gone" {
            status.gone = true;
        }
    }
}

fn fields(line: &str) -> Vec<&str> {
    line.split(SEP).collect()
}

fn parse_branches(out: &str) -> Vec<Branch> {
    out.lines()
        .filter_map(|line| {
            let f = fields(line);
            let [head, name, upstream, track, date, subject] = f.as_slice() else {
                return None;
            };
            Some(Branch {
                name: (*name).to_owned(),
                current: *head == "*",
                upstream: (*upstream).to_owned(),
                track: (*track).to_owned(),
                date: date.parse().unwrap_or(0),
                subject: (*subject).to_owned(),
            })
        })
        .collect()
}

fn parse_commits(out: &str) -> Vec<Commit> {
    out.lines()
        .filter_map(|line| {
            let f = fields(line);
            let [hash, short, author, date, refs, subject] = f.as_slice() else {
                return None;
            };
            Some(Commit {
                hash: (*hash).to_owned(),
                short: (*short).to_owned(),
                author: (*author).to_owned(),
                date: date.parse().unwrap_or(0),
                refs: (*refs).to_owned(),
                subject: (*subject).to_owned(),
                pushed: true,
            })
        })
        .collect()
}

fn parse_stashes(out: &str) -> Vec<Stash> {
    out.lines()
        .filter_map(|line| {
            let f = fields(line);
            let [name, date, message] = f.as_slice() else {
                return None;
            };
            Some(Stash {
                name: (*name).to_owned(),
                date: date.parse().unwrap_or(0),
                message: (*message).to_owned(),
            })
        })
        .collect()
}

/// How long ago Unix time `then` was, compactly (`5m`, `3h`, `2d`, `4w`, `1y`).
pub fn age(then: i64, now: i64) -> String {
    let secs = (now - then).max(0);
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s if s < 604_800 => format!("{}d", s / 86_400),
        s if s < 31_536_000 => format!("{}w", s / 604_800),
        s => format!("{}y", s / 31_536_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn remotes_should_be_listed_once_each() {
        let out = "origin\thttps://github.com/o/r.git (fetch)\norigin\thttps://github.com/o/r.git (push)\nup\tgit@x:y.git (fetch)\n";
        let remotes = parse_remotes(out);
        assert_eq!(remotes.len(), 2);
        assert_eq!(remotes[0].url, "https://github.com/o/r.git");
        assert_eq!(remotes[1].name, "up");
    }

    #[test]
    fn ssh_url_should_come_from_the_https_one() {
        assert_eq!(
            ssh_url("https://github.com/o/r").as_deref(),
            Some("git@github.com:o/r.git")
        );
        assert_eq!(ssh_url("git@x:y.git"), None);
    }

    #[test]
    fn status_should_read_branch_tracking_and_files() {
        let out = "## main...origin/main [ahead 2, behind 1]\0M  src/a.rs\0 M b.rs\0R  new.rs\0old.rs\0?? notes.txt\0UU c.rs\0";
        let status = parse_status(out);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        let paths: Vec<&str> = status.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["src/a.rs", "b.rs", "new.rs", "notes.txt", "c.rs"]);
        assert_eq!(status.files[2].from.as_deref(), Some("old.rs"));
        assert!(status.files[0].fully_staged());
        assert!(status.files[1].has_unstaged() && !status.files[1].has_staged());
        assert!(status.files[3].is_untracked());
        assert!(status.files[4].is_conflict() && !status.files[4].has_staged());
    }

    #[test]
    fn status_should_handle_new_and_detached_repositories() {
        assert_eq!(
            parse_status("## No commits yet on main\0")
                .branch
                .as_deref(),
            Some("main")
        );
        assert_eq!(parse_status("## HEAD (no branch)\0").branch, None);
    }

    #[test]
    fn gone_upstreams_should_be_noticed() {
        assert!(parse_status("## feat...origin/feat [gone]\0").gone);
    }

    #[test]
    fn branches_should_parse() {
        let out = "*\u{1f}main\u{1f}origin/main\u{1f}[ahead 1]\u{1f}1700000000\u{1f}Fix\n \u{1f}dev\u{1f}\u{1f}\u{1f}1690000000\u{1f}Wip\n";
        let branches = parse_branches(out);
        assert!(branches[0].current && !branches[1].current);
        assert_eq!(branches[1].upstream, "");
    }

    #[test]
    fn commits_should_parse_refs_and_subject() {
        let out = "abc123\u{1f}abc\u{1f}Ann\u{1f}1700000000\u{1f}HEAD -> main\u{1f}Add a feature\n";
        let commit = &parse_commits(out)[0];
        assert_eq!(
            (commit.short.as_str(), commit.subject.as_str()),
            ("abc", "Add a feature")
        );
    }

    #[test]
    fn stashes_should_parse() {
        let stash = &parse_stashes("stash@{0}\u{1f}1700000000\u{1f}On main: wip\n")[0];
        assert_eq!(stash.name, "stash@{0}");
    }

    #[test]
    fn age_should_pick_a_unit() {
        assert_eq!(age(0, 7200), "2h");
        assert_eq!(age(0, 3 * 86_400), "3d");
    }

    /// A scratch repository with one commit, for tests that run real git.
    fn scratch() -> Option<(tempdir::Dir, Git)> {
        let dir = tempdir::Dir::new()?;
        let git = Git {
            root: dir.0.clone(),
        };
        git.run(&["init", "-q", "-b", "main"]).ok()?;
        git.run(&["config", "user.email", "t@example.com"]).ok()?;
        git.run(&["config", "user.name", "T"]).ok()?;
        git.run(&["config", "commit.gpgsign", "false"]).ok()?;
        std::fs::write(dir.0.join("a.txt"), "one\n").ok()?;
        git.run(&["add", "."]).ok()?;
        git.run(&["commit", "-q", "-m", "First"]).ok()?;
        Some((dir, git))
    }

    mod tempdir {
        /// A folder removed when dropped.
        pub struct Dir(pub std::path::PathBuf);

        impl Dir {
            pub fn new() -> Option<Self> {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_nanos();
                let path = std::env::temp_dir().join(format!("super-git-test-{nanos}"));
                std::fs::create_dir_all(&path).ok()?;
                Some(Self(path))
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn snapshot_should_see_a_real_repository() {
        let Some((dir, git)) = scratch() else {
            return; // git is not installed
        };
        std::fs::write(dir.0.join("a.txt"), "two\n").unwrap();
        git.run(&["stash", "push", "-m", "wip"]).unwrap();
        std::fs::write(dir.0.join("b.txt"), "new\n").unwrap();
        let snapshot = git.snapshot().unwrap();
        assert_eq!(snapshot.status.branch.as_deref(), Some("main"));
        assert_eq!(snapshot.status.files[0].path, "b.txt");
        assert_eq!(snapshot.commits[0].subject, "First");
        assert!(!snapshot.commits[0].pushed);
        assert_eq!(snapshot.branches[0].name, "main");
        assert!(snapshot.stashes[0].message.ends_with("wip"));
        assert!(git.file_diff(&snapshot.status.files[0]).contains("new"));
    }
}
