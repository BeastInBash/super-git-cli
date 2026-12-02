//! The interactive dashboard.
//!
//! `gh` calls that only fetch data run on background threads and report back
//! over a channel, so the UI never freezes. Actions that need the terminal
//! (checkout, merge prompts, the pager) suspend the dashboard while they run.

mod app;
mod ui;

use std::io::{self, BufRead, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, enable_raw_mode};

use crate::commands;
use crate::error::{Error, Result};
use crate::gh::auth::Account;
use crate::gh::{Gh, Runner, pr};
use app::{Action, App, Message, StatusKind};

/// How many PRs the dashboard loads per list.
const LIST_LIMIT: u32 = 100;

/// How long to wait for input before checking for background results.
const TICK: Duration = Duration::from_millis(100);

/// Runs the dashboard until the user quits.
///
/// # Errors
/// Fails if the terminal cannot be used.
pub fn run<R>(gh: &Gh<R>, account: Account) -> Result<()>
where
    R: Runner + Clone + Send + 'static,
{
    let mut dashboard = Dashboard::new(gh.clone());
    dashboard.app.account = Some(account.login);
    let mut terminal = ratatui::init();
    let result = dashboard.run(&mut terminal);
    ratatui::restore();
    result
}

struct Dashboard<R> {
    gh: Gh<R>,
    app: App,
    tx: Sender<Message>,
    rx: Receiver<Message>,
}

impl<R> Dashboard<R>
where
    R: Runner + Clone + Send + 'static,
{
    fn new(gh: Gh<R>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            gh,
            app: App::default(),
            tx,
            rx,
        }
    }

    fn run(mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.load_repo();
        self.load_pull_requests();
        while !self.app.should_quit {
            terminal.draw(|frame| ui::draw(frame, &mut self.app))?;
            while let Ok(message) = self.rx.try_recv() {
                self.app.apply(message);
            }
            if event::poll(TICK)?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                let action = self.app.handle_key(key);
                self.perform(action, terminal)?;
            }
        }
        Ok(())
    }

    fn perform(&mut self, action: Action, terminal: &mut DefaultTerminal) -> Result<()> {
        match action {
            Action::None => {}
            Action::Refresh => self.load_pull_requests(),
            Action::OpenInBrowser(number) => {
                let cmd = pr::view(number, true);
                match self.gh.spawn(&cmd) {
                    Ok(()) => self.app.set_status(StatusKind::Info, format!("$ {cmd}")),
                    Err(err) => self.app.set_status(StatusKind::Error, err.to_string()),
                }
            }
            Action::Checkout(number) => {
                let cmd = pr::checkout(number);
                let result = suspended(terminal, &format!("$ {cmd}"), Pause::Yes, || {
                    self.gh.run(&cmd)
                })?;
                self.report(
                    result.map_err(Error::from),
                    format!("Checked out #{number}"),
                );
            }
            Action::View(number) => {
                let cmd = pr::view(number, false);
                let result = suspended(terminal, &format!("$ {cmd}"), Pause::Yes, || {
                    self.gh.run(&cmd)
                })?;
                if let Err(err) = result {
                    self.app.set_status(StatusKind::Error, err.to_string());
                }
            }
            Action::Merge(number) => {
                let title = format!("Merging #{number}");
                let result = suspended(terminal, &title, Pause::Yes, || {
                    commands::pr::merge_number(&self.gh, number)
                })?;
                self.report(result, format!("Merge of #{number} finished"));
                self.load_pull_requests();
            }
            Action::SwitchAccount => {
                let result = suspended(terminal, "Switch GitHub account", Pause::No, || {
                    commands::account::switch(&self.gh, None)
                })?;
                match result {
                    Ok(account) => {
                        let text = format!("Using {} on {}", account.login, account.host);
                        self.app.set_status(StatusKind::Success, text);
                        self.app.account = Some(account.login);
                        self.load_repo();
                        self.load_pull_requests();
                    }
                    Err(err) => self.report(Err(err), String::new()),
                }
            }
        }
        Ok(())
    }

    fn report(&mut self, result: Result<()>, success: String) {
        match result {
            Ok(()) => self.app.set_status(StatusKind::Success, success),
            Err(Error::Cancelled) => self.app.set_status(StatusKind::Info, "Cancelled"),
            Err(err) => self.app.set_status(StatusKind::Error, err.to_string()),
        }
    }

    fn load_repo(&self) {
        let gh = self.gh.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            // The receiver only disappears when the dashboard has exited.
            let _ = tx.send(Message::Repo(gh.repo()));
        });
    }

    fn load_pull_requests(&mut self) {
        let request = self.app.start_loading();
        let filter = self.app.filter;
        let gh = self.gh.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = gh.pull_requests(filter, LIST_LIMIT);
            // The receiver only disappears when the dashboard has exited.
            let _ = tx.send(Message::PullRequests { request, result });
        });
    }
}

/// Whether to wait for Enter before returning to the dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pause {
    /// Wait, so the user can read `gh`'s output.
    Yes,
    /// Return at once, e.g. after a prompt whose answer is the result.
    No,
}

/// Hands the terminal to `f` (for `gh` output or prompts), optionally waits
/// for Enter, then restores the dashboard.
fn suspended<T>(
    terminal: &mut DefaultTerminal,
    title: &str,
    pause: Pause,
    f: impl FnOnce() -> T,
) -> io::Result<T> {
    ratatui::restore();
    println!("\n  {title}\n");
    let output = f();
    if pause == Pause::Yes {
        print!("\n  Press Enter to return to super-git…");
        io::stdout().flush()?;
        io::stdin().lock().read_line(&mut String::new())?;
    }

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    terminal.clear()?;
    Ok(output)
}
