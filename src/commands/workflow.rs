//! `super-git workflow …`: the repository's GitHub Actions workflows.

use inquire::Select;

use super::{confirm_and_run, pick_branch};
use crate::cli::RunOptions;
use crate::error::{Error, Result};
use crate::gh::run::{self, Workflow};
use crate::gh::{Gh, Runner};

/// Prints the repository's workflows.
///
/// # Errors
/// Fails if `gh` fails.
pub fn list<R: Runner>(gh: &Gh<R>) -> Result<()> {
    let workflows = gh.workflows()?;
    if workflows.is_empty() {
        println!("This repository has no workflows.");
        return Ok(());
    }
    for workflow in &workflows {
        let state = if workflow.state == "active" {
            ""
        } else {
            "  (disabled)"
        };
        println!("{:<30} {}{state}", workflow.name, workflow.path);
    }
    Ok(())
}

/// Starts a workflow manually (`workflow_dispatch`), asking for the workflow
/// and branch when not given. `gh` then asks for the workflow's inputs.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails, e.g. because the workflow
/// has no `workflow_dispatch` trigger.
pub fn run<R: Runner>(
    gh: &Gh<R>,
    workflow: Option<&str>,
    git_ref: Option<String>,
    opts: RunOptions,
) -> Result<()> {
    let workflows: Vec<Workflow> = gh
        .workflows()?
        .into_iter()
        .filter(|w| w.state == "active")
        .collect();
    let workflow = match workflow {
        Some(name) => find(workflows, name)?,
        None if workflows.is_empty() => return Err(Error::NothingToPick("active workflows")),
        None => Select::new("Run which workflow?", workflows)
            .with_help_message("Only workflows with a `workflow_dispatch` trigger can be run")
            .prompt()?,
    };
    let git_ref = match git_ref {
        Some(git_ref) => git_ref,
        None => pick_branch(gh, "Run on which branch?")?,
    };
    confirm_and_run(gh, &run::dispatch(workflow.id, &git_ref), opts)?;
    if !opts.dry_run {
        println!("Follow it with: super-git run watch");
    }
    Ok(())
}

/// Finds a workflow by name, file name or path, ignoring case.
fn find(workflows: Vec<Workflow>, name: &str) -> Result<Workflow> {
    let available = workflows
        .iter()
        .map(|w| w.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    workflows
        .into_iter()
        .find(|w| {
            w.name.eq_ignore_ascii_case(name)
                || w.path.eq_ignore_ascii_case(name)
                || w.path
                    .rsplit('/')
                    .next()
                    .is_some_and(|file| file.eq_ignore_ascii_case(name))
        })
        .ok_or_else(|| Error::UnknownWorkflow {
            name: name.to_owned(),
            available,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn workflows() -> Vec<Workflow> {
        vec![Workflow {
            id: 1,
            name: "CI".into(),
            path: ".github/workflows/ci.yml".into(),
            state: "active".into(),
        }]
    }

    #[test]
    fn find_should_match_name_ignoring_case() {
        assert_eq!(find(workflows(), "ci").unwrap().id, 1);
    }

    #[test]
    fn find_should_match_file_name() {
        assert_eq!(find(workflows(), "ci.yml").unwrap().id, 1);
    }

    #[test]
    fn find_should_list_available_workflows_when_unknown() {
        let err = find(workflows(), "deploy").unwrap_err();
        assert_eq!(
            err.to_string(),
            "no active workflow named `deploy` (available: CI)"
        );
    }
}
