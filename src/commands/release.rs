//! `super-git release …`: list, create, view, download and delete releases.

use std::fs;
use std::path::Path;

use inquire::list_option::ListOption;
use inquire::validator::Validation;
use inquire::{MultiSelect, Select, Text};

use super::{ask_long_text, confirm_and_run, confirm_destructive, pick_branch, truncate};
use crate::cli::{NewReleaseArgs, RunOptions};
use crate::error::{Error, Result};
use crate::gh::release::{self, Asset, Download, NewRelease, Notes, Release, next_versions};
use crate::gh::{Gh, Runner};
use crate::time;

/// How many releases to offer in pickers and to look through for the latest version.
const PICKER_LIMIT: u32 = 50;

/// Prints releases as a table.
///
/// # Errors
/// Fails if `gh` fails.
pub fn list<R: Runner>(gh: &Gh<R>, limit: u32) -> Result<()> {
    let releases = gh.releases(limit)?;
    if releases.is_empty() {
        println!("No releases yet. Create one with: super-git release new");
        return Ok(());
    }
    let now = time::now();
    for release in &releases {
        println!(
            "{:<20} {:<44} {:<12} {}",
            truncate(&release.tag_name, 20),
            truncate(release.title(), 44),
            release.kind().label(),
            time::ago(release.date(), now),
        );
    }
    Ok(())
}

/// Creates a release, asking for anything not given on the command line.
///
/// # Errors
/// Fails if a prompt is cancelled, a file to attach is missing, or `gh` fails.
pub fn new<R: Runner>(gh: &Gh<R>, args: NewReleaseArgs) -> Result<()> {
    let prompt = !args.no_prompt;
    let tag = match args.tag {
        Some(tag) => tag,
        None => ask_tag(gh)?,
    };
    let target = match args.target {
        Some(target) => Some(target),
        None if prompt => ask_target(gh)?,
        None => None,
    };
    let notes = match args.notes {
        Some(notes) => Notes::Text(notes),
        None if args.generate_notes || !prompt => Notes::Generate,
        None => ask_notes()?,
    };
    let title = match args.title {
        Some(title) => Some(title),
        None if prompt => ask_title(&notes)?,
        None => None,
    };
    let (draft, prerelease) = if args.draft || args.prerelease || !prompt {
        (args.draft, args.prerelease)
    } else {
        ask_kind(&tag)?
    };
    let files = if args.files.is_empty() && prompt {
        ask_files()?
    } else {
        args.files
    };
    let release = NewRelease {
        tag,
        title,
        notes,
        target,
        draft,
        prerelease,
        files,
    };
    confirm_and_run(gh, &release::create(&release), args.run)
}

/// Creates a release with every question asked (used by the dashboard).
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn new_interactive<R: Runner>(gh: &Gh<R>) -> Result<()> {
    new(
        gh,
        NewReleaseArgs {
            tag: None,
            title: None,
            notes: None,
            generate_notes: false,
            target: None,
            draft: false,
            prerelease: false,
            files: Vec::new(),
            no_prompt: false,
            run: RunOptions::default(),
        },
    )
}

/// Shows a release in the terminal or opens it in the browser.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn view<R: Runner>(gh: &Gh<R>, tag: Option<String>, web: bool) -> Result<()> {
    let tag = resolve(gh, tag, "View which release?")?;
    Ok(gh.run(&release::view(&tag, web))?)
}

/// Downloads a release's files or source code, asking which when not given.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn download<R: Runner>(
    gh: &Gh<R>,
    tag: Option<String>,
    what: Option<Download>,
    dir: Option<String>,
) -> Result<()> {
    let tag = resolve(gh, tag, "Download from which release?")?;
    let what = match what {
        Some(what) => what,
        None => ask_download(gh, &tag)?,
    };
    let dir = match dir {
        Some(dir) => dir,
        None => Text::new("Save to:").with_default(".").prompt()?,
    };
    let cmd = release::download(&tag, &what, &dir);
    println!("  $ {cmd}");
    gh.run(&cmd)?;
    println!("✓ Downloaded to {dir}");
    Ok(())
}

/// Deletes a release (and optionally its tag) after a confirmation that defaults to no.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn delete<R: Runner>(
    gh: &Gh<R>,
    tag: Option<String>,
    cleanup_tag: Option<bool>,
    opts: RunOptions,
) -> Result<()> {
    let tag = resolve(gh, tag, "Delete which release?")?;
    let cleanup_tag = match cleanup_tag {
        Some(cleanup) => cleanup,
        None => inquire::Confirm::new(&format!("Also delete the git tag {tag}?"))
            .with_default(false)
            .with_help_message("No keeps the tag, so the release can be recreated from it")
            .prompt()?,
    };
    let question = format!("Delete release {tag}? This can't be undone.");
    confirm_destructive(gh, &release::delete(&tag, cleanup_tag), opts, &question)
}

/// Offers the next patch/minor/major version after the latest release, or
/// asks for a tag when there is no versioned release yet.
fn ask_tag<R: Runner>(gh: &Gh<R>) -> Result<String> {
    let releases = gh.releases(PICKER_LIMIT)?;
    let latest = releases
        .iter()
        .filter(|r| !r.is_draft)
        .find_map(|r| next_versions(&r.tag_name).map(|next| (r, next)));
    let Some((latest, [patch, minor, major])) = latest else {
        return ask_custom_tag("v0.1.0");
    };
    let options = vec![
        format!("{patch}  patch: bug fixes"),
        format!("{minor}  minor: new features"),
        format!("{major}  major: breaking changes"),
        OTHER_TAG.to_owned(),
    ];
    let message = format!("New version (latest is {}):", latest.tag_name);
    let choice = Select::new(&message, options).prompt()?;
    if choice == OTHER_TAG {
        return ask_custom_tag(&patch);
    }
    Ok(choice
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned())
}

const OTHER_TAG: &str = "Something else…";

fn ask_custom_tag(default: &str) -> Result<String> {
    Ok(Text::new("Tag:")
        .with_default(default)
        .with_help_message("The git tag to create, e.g. v1.0.0")
        .with_validator(|tag: &str| {
            Ok(
                if tag.trim().is_empty() || tag.contains(char::is_whitespace) {
                    Validation::Invalid("A tag can't be empty or contain spaces".into())
                } else {
                    Validation::Valid
                },
            )
        })
        .prompt()?)
}

/// Asks which branch to tag, but only when there is more than one.
/// `None` means the default branch.
fn ask_target<R: Runner>(gh: &Gh<R>) -> Result<Option<String>> {
    if gh.branches()?.len() <= 1 {
        return Ok(None);
    }
    let default = gh.repo()?.default_branch;
    let branch = pick_branch(gh, "Release from branch:")?;
    Ok((branch != default).then_some(branch))
}

fn ask_notes() -> Result<Notes> {
    const GENERATE: &str = "Generate from merged pull requests and commits";
    const WRITE: &str = "Write them myself";
    const NONE: &str = "No notes";
    let choice = Select::new("Release notes:", vec![GENERATE, WRITE, NONE]).prompt()?;
    Ok(match choice {
        GENERATE => Notes::Generate,
        WRITE => Notes::Text(ask_long_text("Notes:", true)?),
        _ => Notes::Text(String::new()),
    })
}

fn ask_title(notes: &Notes) -> Result<Option<String>> {
    let help = match notes {
        Notes::Generate => "Optional — leave empty for a generated title",
        Notes::Text(_) => "Optional — leave empty to use the tag",
    };
    let title = Text::new("Title:").with_help_message(help).prompt()?;
    let title = title.trim();
    Ok((!title.is_empty()).then(|| title.to_owned()))
}

/// Returns `(draft, prerelease)`. Tags like `v2.0.0-rc.1` suggest a pre-release.
fn ask_kind(tag: &str) -> Result<(bool, bool)> {
    const PUBLISH: &str = "Publish now";
    const PRERELEASE: &str = "Publish as a pre-release";
    const DRAFT: &str = "Save as a draft (publish later on GitHub)";
    let mut options = vec![PUBLISH, PRERELEASE, DRAFT];
    if tag.contains('-') {
        options.swap(0, 1);
    }
    Ok(match Select::new("Publish:", options).prompt()? {
        PRERELEASE => (false, true),
        DRAFT => (true, false),
        _ => (false, false),
    })
}

fn ask_files() -> Result<Vec<String>> {
    let input = Text::new("Files to attach:")
        .with_help_message("Optional — paths separated by spaces; dist/* attaches a whole folder")
        .with_validator(|input: &str| {
            Ok(match expand_files(input) {
                Ok(_) => Validation::Valid,
                Err(message) => Validation::Invalid(message.into()),
            })
        })
        .prompt()?;
    expand_files(&input).map_err(|_| Error::Cancelled)
}

/// Splits `input` on whitespace and expands a `*` or `?` in the last part of
/// each path. Every path must exist and every pattern must match a file.
fn expand_files(input: &str) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for word in input.split_whitespace() {
        let path = Path::new(word);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(word);
        if !name.contains(['*', '?']) {
            if !path.is_file() {
                return Err(format!("{word} is not a file"));
            }
            files.push(word.to_owned());
            continue;
        }
        let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty());
        let dir = parent.unwrap_or(Path::new("."));
        if !dir.is_dir() {
            return Err(format!("{} is not a folder", dir.display()));
        }
        let entries =
            fs::read_dir(dir).map_err(|e| format!("can't read {}: {e}", dir.display()))?;
        let mut matched: Vec<String> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|p| p.is_file())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| wildcard_match(name, n))
            })
            .map(|p| match parent {
                Some(_) => p.display().to_string(),
                // Keep `app.zip` rather than `./app.zip` for a bare pattern.
                None => p
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            })
            .collect();
        if matched.is_empty() {
            return Err(format!("{word} matches no files"));
        }
        matched.sort();
        files.append(&mut matched);
    }
    Ok(files)
}

/// Matches `text` against a pattern where `*` is any run of characters and
/// `?` is one character.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                backtrack = Some((p, t));
                p += 1;
            }
            Some(&c) if c == '?' || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((star, matched)) => {
                    p = star + 1;
                    t = matched + 1;
                    backtrack = Some((star, matched + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// The choices offered by [`ask_download`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadChoice {
    AllFiles(usize),
    ChooseFiles,
    Source(&'static str),
}

impl std::fmt::Display for DownloadChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AllFiles(count) => write!(f, "All {count} files"),
            Self::ChooseFiles => f.write_str("Choose files…"),
            Self::Source(format) => write!(f, "Source code ({format})"),
        }
    }
}

fn ask_download<R: Runner>(gh: &Gh<R>, tag: &str) -> Result<Download> {
    let details = gh.release(Some(tag))?;
    let mut options = Vec::new();
    if !details.assets.is_empty() {
        options.push(DownloadChoice::AllFiles(details.assets.len()));
        options.push(DownloadChoice::ChooseFiles);
    }
    options.push(DownloadChoice::Source("zip"));
    options.push(DownloadChoice::Source("tar.gz"));
    Ok(match Select::new("Download:", options).prompt()? {
        DownloadChoice::AllFiles(_) => Download::Assets(Vec::new()),
        DownloadChoice::Source(format) => Download::Source(format),
        DownloadChoice::ChooseFiles => {
            let picked = MultiSelect::new("Files:", details.assets)
                .with_help_message("Space to select, → for all, type to filter, Enter when done")
                .with_validator(|picked: &[ListOption<&Asset>]| {
                    Ok(if picked.is_empty() {
                        Validation::Invalid("Pick at least one file".into())
                    } else {
                        Validation::Valid
                    })
                })
                .prompt()?;
            Download::Assets(picked.into_iter().map(|a| a.name).collect())
        }
    })
}

fn resolve<R: Runner>(gh: &Gh<R>, tag: Option<String>, message: &str) -> Result<String> {
    match tag {
        Some(tag) => Ok(tag),
        None => pick(gh, message).map(|release| release.tag_name),
    }
}

fn pick<R: Runner>(gh: &Gh<R>, message: &str) -> Result<Release> {
    let releases = gh.releases(PICKER_LIMIT)?;
    if releases.is_empty() {
        return Err(Error::NothingToPick("releases"));
    }
    Ok(Select::new(message, releases).with_page_size(15).prompt()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn star_should_match_any_suffix() {
        assert!(wildcard_match("app-*.tar.gz", "app-linux-x64.tar.gz"));
    }

    #[test]
    fn star_should_not_match_a_different_extension() {
        assert!(!wildcard_match("*.zip", "app.tar.gz"));
    }

    #[test]
    fn question_mark_should_match_one_character() {
        assert!(wildcard_match("v?.txt", "v1.txt"));
    }

    #[test]
    fn missing_file_should_be_rejected() {
        assert!(expand_files("definitely-not-here.bin").is_err());
    }

    #[test]
    fn pattern_should_expand_to_matching_files() {
        let files = expand_files("Cargo.*").unwrap();
        assert_eq!(files, ["Cargo.lock", "Cargo.toml"]);
    }
}
