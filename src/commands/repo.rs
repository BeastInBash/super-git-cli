//! `super-git repo …`: create, publish, clone, fork, list and view
//! repositories.

use std::fmt;
use std::path::Path;

use inquire::{Confirm, Select, Text};

use super::{confirm_and_run, truncate};
use crate::cli::{NewRepoArgs, RunOptions};
use crate::error::{Error, Result};
use crate::gh::repo::{
    self, Contents, NewRepository, RepoFilter, Repository, SearchResult, Visibility,
};
use crate::gh::{Gh, GhCommand, Runner};
use crate::git::{self, FolderState};
use crate::time;

/// How many of your repositories to offer when cloning.
const PICKER_LIMIT: u32 = 200;
/// How many search results to offer.
const SEARCH_LIMIT: u32 = 30;
/// The message of the first commit when publishing a folder.
const FIRST_COMMIT_MESSAGE: &str = "Initial commit";

/// Prints repositories as a table.
///
/// # Errors
/// Fails if `gh` fails.
pub fn list<R: Runner>(
    gh: &Gh<R>,
    owner: Option<&str>,
    filter: RepoFilter,
    limit: u32,
) -> Result<()> {
    let repos = gh.repositories(owner, filter, limit)?;
    if repos.is_empty() {
        println!("No repositories match \"{}\".", filter.label());
        return Ok(());
    }
    let now = time::now();
    for repo in &repos {
        println!(
            "{:<40} {:<8} {:<12} ★{:<5} {:<8} {}",
            truncate(&repo.name_with_owner, 40),
            repo.visibility.to_lowercase(),
            truncate(repo.language(), 12),
            repo.stargazer_count,
            time::ago(&repo.updated_at, now),
            truncate(&repo.description, 50),
        );
    }
    Ok(())
}

/// Shows a repository's README in the terminal, or opens it in the browser.
///
/// # Errors
/// Fails if `gh` fails.
pub fn view<R: Runner>(gh: &Gh<R>, repo: Option<&str>, web: bool) -> Result<()> {
    Ok(gh.run(&repo::view(repo, web))?)
}

/// Creates a repository: either publishes the current folder or creates an
/// empty one, asking for anything not given on the command line.
///
/// # Errors
/// Fails if a prompt is cancelled, or `git` or `gh` fails.
pub fn new<R: Runner>(gh: &Gh<R>, args: NewRepoArgs) -> Result<()> {
    let prompt = !args.no_prompt;
    let cwd = std::env::current_dir().map_err(|source| Error::File {
        path: ".".to_owned(),
        source,
    })?;
    let state = git::folder_state(&cwd);
    let publish = choose_mode(&state, &cwd, args.empty, prompt)?;
    let folder = match &state {
        FolderState::NotARepository => cwd.clone(),
        FolderState::NoCommits { root }
        | FolderState::Unpublished { root }
        | FolderState::Published { root, .. } => root.clone(),
    };

    let name = match args.name {
        Some(name) => name,
        None => ask_name(&folder, publish, prompt)?,
    };
    let name = choose_owner(gh, name, prompt)?;
    let visibility = match args.visibility {
        Some(visibility) => visibility,
        None if prompt => Select::new("Who can see it?", Visibility::CHOICES.to_vec()).prompt()?,
        None => Visibility::Private,
    };
    let description = match args.description {
        Some(description) => description,
        None if prompt => Text::new("Description:")
            .with_help_message("Optional")
            .prompt()?,
        None => String::new(),
    };

    if publish {
        publish_folder(
            gh,
            &state,
            &folder,
            name,
            visibility,
            description,
            prompt,
            args.run,
        )
    } else {
        let contents = ask_empty_contents(gh, &cwd, &state, prompt)?;
        let new = NewRepository {
            name,
            visibility,
            description,
            contents,
        };
        confirm_and_run(gh, &repo::create(&new), args.run)
    }
}

/// Whether to publish the folder (`true`) or create an empty repository.
fn choose_mode(state: &FolderState, cwd: &Path, force_empty: bool, prompt: bool) -> Result<bool> {
    if force_empty {
        return Ok(false);
    }
    if let FolderState::Published { origin, .. } = state {
        println!(
            "This folder is already on GitHub ({origin}), so a new empty repository will be created."
        );
        return Ok(false);
    }
    if !prompt {
        return Ok(true);
    }
    let folder_name = cwd.file_name().map_or_else(
        || cwd.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let publish = format!("Publish this folder ({folder_name}) to GitHub");
    let empty = "Create a new, empty repository".to_owned();
    let choice =
        Select::new("What do you want to create?", vec![publish.clone(), empty]).prompt()?;
    Ok(choice == publish)
}

fn ask_name(folder: &Path, publish: bool, prompt: bool) -> Result<String> {
    let suggested = folder
        .file_name()
        .map(|n| repo::sanitize_name(&n.to_string_lossy()))
        .filter(|_| publish)
        .unwrap_or_default();
    if !prompt && !suggested.is_empty() {
        return Ok(suggested);
    }
    let mut text = Text::new("Repository name:").with_validator(|name: &str| {
        Ok(if repo::is_valid_name(name) {
            inquire::validator::Validation::Valid
        } else {
            inquire::validator::Validation::Invalid(
                "Use only letters, digits, '-', '_' and '.'".into(),
            )
        })
    });
    if !suggested.is_empty() {
        text = text.with_default(&suggested);
    }
    Ok(text.prompt()?)
}

/// Offers your organizations as owners; returns `NAME` or `ORG/NAME`.
fn choose_owner<R: Runner>(gh: &Gh<R>, name: String, prompt: bool) -> Result<String> {
    if !prompt || name.contains('/') {
        return Ok(name);
    }
    let organizations = gh.organizations()?;
    if organizations.is_empty() {
        return Ok(name);
    }
    let login = gh.login()?;
    let mut owners = vec![login.clone()];
    owners.extend(organizations);
    let owner = Select::new("Owner:", owners).prompt()?;
    Ok(if owner == login {
        name
    } else {
        format!("{owner}/{name}")
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "each value comes from a separate prompt; a struct would only rename them"
)]
fn publish_folder<R: Runner>(
    gh: &Gh<R>,
    state: &FolderState,
    folder: &Path,
    name: String,
    visibility: Visibility,
    description: String,
    prompt: bool,
    opts: RunOptions,
) -> Result<()> {
    let steps = git::first_commit_steps(state, FIRST_COMMIT_MESSAGE);
    let gitignore_path = folder.join(".gitignore");
    let gitignore = if !steps.is_empty() && prompt && !gitignore_path.exists() {
        ask_gitignore(gh, folder, "Add a .gitignore before the first commit?")?
    } else {
        None
    };
    let create = repo::create(&NewRepository {
        name,
        visibility,
        description,
        contents: Contents::Publish {
            source: source_arg(folder),
        },
    });

    println!();
    if !steps.is_empty() {
        println!(
            "  Every file in {} will be committed, except those .gitignore excludes.",
            folder.display()
        );
    }
    if let Some(template) = &gitignore {
        println!("  write .gitignore ({template} template)");
    }
    for step in &steps {
        println!("  $ {step}");
    }
    println!("  $ {create}");
    if opts.dry_run {
        return Ok(());
    }
    if !opts.yes && !Confirm::new("Run these?").with_default(true).prompt()? {
        return Ok(());
    }

    if let Some(template) = &gitignore {
        let contents = gh.gitignore_template(template)?;
        std::fs::write(&gitignore_path, contents).map_err(|source| Error::File {
            path: gitignore_path.display().to_string(),
            source,
        })?;
    }
    for step in &steps {
        step.run(folder)?;
    }
    Ok(gh.run(&create)?)
}

/// `.` when `folder` is the current directory (for a readable command),
/// otherwise its full path.
fn source_arg(folder: &Path) -> String {
    let is_cwd = std::env::current_dir().is_ok_and(|cwd| cwd == folder);
    if is_cwd {
        ".".to_owned()
    } else {
        folder.display().to_string()
    }
}

fn ask_empty_contents<R: Runner>(
    gh: &Gh<R>,
    cwd: &Path,
    state: &FolderState,
    prompt: bool,
) -> Result<Contents> {
    if !prompt {
        return Ok(Contents::default());
    }
    let readme = Confirm::new("Add a README?").with_default(true).prompt()?;
    let gitignore = ask_gitignore(gh, cwd, "Add a .gitignore?")?;
    let license = ask_license(gh)?;
    // Cloning inside another repository would nest one in the other.
    let inside_repo = !matches!(state, FolderState::NotARepository);
    let clone = Confirm::new("Clone it into this folder?")
        .with_default(!inside_repo)
        .prompt()?;
    Ok(Contents::Empty {
        readme,
        gitignore,
        license,
        clone,
    })
}

/// An optional choice in a picker: "none", or one of the items.
enum Optional<T> {
    None(&'static str),
    Some(T),
}

impl<T: fmt::Display> fmt::Display for Optional<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None(label) => f.write_str(label),
            Self::Some(item) => item.fmt(f),
        }
    }
}

/// Asks for a `.gitignore` template, preselecting one that matches the
/// project in `folder` (Rust, Node, Go, Python, …).
fn ask_gitignore<R: Runner>(gh: &Gh<R>, folder: &Path, message: &str) -> Result<Option<String>> {
    let templates = gh.gitignore_templates()?;
    let suggested = suggest_gitignore(folder);
    let start = suggested
        .and_then(|s| templates.iter().position(|t| t == s))
        .map_or(0, |i| i + 1);
    let mut options = vec![Optional::None("No .gitignore")];
    options.extend(templates.into_iter().map(Optional::Some));
    let choice = Select::new(message, options)
        .with_starting_cursor(start)
        .with_help_message("Type to search; keeps build output and secrets out of git")
        .prompt()?;
    Ok(match choice {
        Optional::None(_) => None,
        Optional::Some(template) => Some(template),
    })
}

fn ask_license<R: Runner>(gh: &Gh<R>) -> Result<Option<String>> {
    let mut options = vec![Optional::None("No license")];
    options.extend(gh.licenses()?.into_iter().map(Optional::Some));
    let choice = Select::new("Add a license?", options)
        .with_help_message("Type to search, e.g. MIT")
        .prompt()?;
    Ok(match choice {
        Optional::None(_) => None,
        Optional::Some(license) => Some(license.key),
    })
}

/// The `.gitignore` template matching marker files in `folder`.
fn suggest_gitignore(folder: &Path) -> Option<&'static str> {
    const MARKERS: [(&str, &str); 8] = [
        ("Cargo.toml", "Rust"),
        ("package.json", "Node"),
        ("go.mod", "Go"),
        ("pyproject.toml", "Python"),
        ("requirements.txt", "Python"),
        ("pom.xml", "Maven"),
        ("build.gradle", "Gradle"),
        ("Gemfile", "Ruby"),
    ];
    MARKERS
        .iter()
        .find(|(file, _)| folder.join(file).exists())
        .map(|&(_, template)| template)
}

/// Clones a repository, letting the user pick or search for one if none is given.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn clone<R: Runner>(gh: &Gh<R>, repo: Option<String>, dir: Option<String>) -> Result<()> {
    let repo = match repo {
        Some(repo) => repo,
        None => pick_repository(gh)?,
    };
    let default_dir = repo::repo_name(&repo).to_owned();
    let dir = match dir {
        Some(dir) => dir,
        None => Text::new("Clone into folder:")
            .with_default(&default_dir)
            .prompt()?,
    };
    let dir = (dir != default_dir).then_some(dir);
    run_and_print(gh, &repo::clone(&repo, dir.as_deref()))?;
    println!(
        "\n✓ Cloned. Next: cd {}",
        dir.as_deref().unwrap_or(&default_dir)
    );
    Ok(())
}

/// Clones `repo` into a folder named after it (used by the dashboard).
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn clone_named<R: Runner>(gh: &Gh<R>, repo: &str) -> Result<()> {
    clone(gh, Some(repo.to_owned()), None)
}

/// Forks a repository: the current one, or one given or searched for.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn fork<R: Runner>(
    gh: &Gh<R>,
    repo: Option<String>,
    clone: Option<bool>,
    opts: RunOptions,
) -> Result<()> {
    let repo = match repo {
        Some(repo) => Some(repo),
        None => match gh.repo() {
            Ok(current)
                if Confirm::new(&format!("Fork {}?", current.full_name))
                    .with_default(true)
                    .prompt()? =>
            {
                None
            }
            _ => Some(search_repository(gh, "Search for the repository to fork:")?),
        },
    };
    let clone = match (&repo, clone) {
        (None, _) => false,
        (Some(_), Some(clone)) => clone,
        (Some(_), None) => Confirm::new("Clone your fork into this folder?")
            .with_default(true)
            .prompt()?,
    };
    confirm_and_run(gh, &repo::fork(repo.as_deref(), clone), opts)
}

/// A choice in the clone picker.
enum CloneChoice {
    Search,
    Repository(Repository),
}

impl fmt::Display for CloneChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Search => f.write_str("🔍 Search all of GitHub…"),
            Self::Repository(repo) => repo.fmt(f),
        }
    }
}

/// Offers your repositories, plus a way to search the rest of GitHub.
fn pick_repository<R: Runner>(gh: &Gh<R>) -> Result<String> {
    let mut options = vec![CloneChoice::Search];
    options.extend(
        gh.repositories(None, RepoFilter::All, PICKER_LIMIT)?
            .into_iter()
            .map(CloneChoice::Repository),
    );
    match Select::new("Clone which repository?", options)
        .with_page_size(15)
        .with_help_message("Type to filter your repositories")
        .prompt()?
    {
        CloneChoice::Search => search_repository(gh, "Search GitHub:"),
        CloneChoice::Repository(repo) => Ok(repo.name_with_owner),
    }
}

/// Asks for a search query (or `owner/name`) and lets the user pick a result.
fn search_repository<R: Runner>(gh: &Gh<R>, message: &str) -> Result<String> {
    let query = Text::new(message)
        .with_help_message("Words to search for, or OWNER/NAME")
        .with_validator(inquire::required!("Type something to search for"))
        .prompt()?;
    if query.split('/').count() == 2 && !query.contains(' ') {
        return Ok(query);
    }
    let results: Vec<SearchResult> = gh.search_repositories(&query, SEARCH_LIMIT)?;
    if results.is_empty() {
        return Err(Error::NothingToPick("repositories matching your search"));
    }
    Ok(Select::new("Which one?", results)
        .with_page_size(15)
        .prompt()?
        .full_name)
}

fn run_and_print<R: Runner>(gh: &Gh<R>, cmd: &GhCommand) -> Result<()> {
    println!("  $ {cmd}");
    Ok(gh.run(cmd)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;

    #[test]
    fn suggest_gitignore_should_detect_rust_projects() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(suggest_gitignore(root), Some("Rust"));
    }

    #[test]
    fn suggest_gitignore_should_return_none_for_unknown_projects() {
        assert_eq!(suggest_gitignore(&root_of("src")), None);
    }

    fn root_of(sub: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(sub)
    }
}
