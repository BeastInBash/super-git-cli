//! `super-git run …`: GitHub Actions workflow runs.

use inquire::Select;

use super::{confirm_and_run, truncate};
use crate::cli::RunOptions;
use crate::error::{Error, Result};
use crate::gh::run::{self, RunFilter, RunQuery, RunState, RunView, WorkflowRun};
use crate::gh::{Gh, Runner};
use crate::time;

/// How many runs to offer in pickers.
const PICKER_LIMIT: u32 = 50;

/// Prints workflow runs as a table.
///
/// # Errors
/// Fails if `gh` fails.
pub fn list<R: Runner>(gh: &Gh<R>, query: &RunQuery) -> Result<()> {
    let runs = gh.runs(query)?;
    if runs.is_empty() {
        println!("No workflow runs match \"{}\".", query.filter.label());
        return Ok(());
    }
    let now = time::now();
    for run in &runs {
        let state = run.state();
        println!(
            "{} {:<9} {:<20} {:<44} {:<20} {:<12} {:<9} {}",
            state.symbol(),
            state.label(),
            truncate(&run.workflow_name, 20),
            truncate(&run.display_title, 44),
            truncate(&run.head_branch, 20),
            truncate(&run.event, 12),
            time::ago(&run.created_at, now),
            run.database_id,
        );
    }
    println!("\nUse the last column with other commands, e.g. `super-git run view <ID>`.");
    Ok(())
}

/// Shows a run's summary, its logs, or its page in the browser.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn view<R: Runner>(gh: &Gh<R>, id: Option<u64>, view: RunView) -> Result<()> {
    let id = resolve(gh, id, RunFilter::Recent, "View which run?")?;
    Ok(gh.run(&run::view(id, view))?)
}

/// Follows a running workflow live until it finishes.
///
/// # Errors
/// Fails if a prompt is cancelled, `gh` fails, or the run fails.
pub fn watch<R: Runner>(gh: &Gh<R>, id: Option<u64>) -> Result<()> {
    let id = resolve(gh, id, RunFilter::Running, "Watch which run?")?;
    Ok(gh.run(&run::watch(id))?)
}

/// Reruns a run, asking whether to rerun only failed jobs when it failed.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn rerun<R: Runner>(
    gh: &Gh<R>,
    id: Option<u64>,
    failed_only: Option<bool>,
    opts: RunOptions,
) -> Result<()> {
    let (id, state) = if let Some(id) = id {
        (id, None)
    } else {
        let run = pick(gh, RunFilter::Recent, "Rerun which run?")?;
        (run.database_id, Some(run.state()))
    };
    rerun_resolved(gh, id, state, failed_only, opts)
}

/// Reruns a run chosen in the dashboard, whose state is already known.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn rerun_known<R: Runner>(gh: &Gh<R>, id: u64, state: RunState) -> Result<()> {
    rerun_resolved(gh, id, Some(state), None, RunOptions::default())
}

fn rerun_resolved<R: Runner>(
    gh: &Gh<R>,
    id: u64,
    state: Option<RunState>,
    failed_only: Option<bool>,
    opts: RunOptions,
) -> Result<()> {
    let failed_only = match failed_only {
        Some(choice) => choice,
        // Offer the choice only when there may be failed jobs to single out.
        None if matches!(state, None | Some(RunState::Failure)) => {
            let options = vec!["Only the failed jobs", "All jobs"];
            Select::new("Rerun:", options).prompt()? == "Only the failed jobs"
        }
        None => false,
    };
    confirm_and_run(gh, &run::rerun(id, failed_only), opts)
}

/// Cancels a run that is still in progress.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn cancel<R: Runner>(gh: &Gh<R>, id: Option<u64>, opts: RunOptions) -> Result<()> {
    let id = resolve(gh, id, RunFilter::Running, "Cancel which run?")?;
    confirm_and_run(gh, &run::cancel(id), opts)
}

fn resolve<R: Runner>(
    gh: &Gh<R>,
    id: Option<u64>,
    filter: RunFilter,
    message: &str,
) -> Result<u64> {
    match id {
        Some(id) => Ok(id),
        None => pick(gh, filter, message).map(|run| run.database_id),
    }
}

/// Lets the user fuzzy-search runs matching `filter` and choose one.
fn pick<R: Runner>(gh: &Gh<R>, filter: RunFilter, message: &str) -> Result<WorkflowRun> {
    let query = RunQuery {
        filter,
        limit: PICKER_LIMIT,
        ..RunQuery::default()
    };
    let runs = gh.runs(&query)?;
    if runs.is_empty() {
        return Err(Error::NothingToPick(match filter {
            RunFilter::Running => "workflow runs in progress",
            RunFilter::Failed => "failed workflow runs",
            RunFilter::Recent => "workflow runs",
        }));
    }
    Ok(Select::new(message, runs).with_page_size(15).prompt()?)
}
