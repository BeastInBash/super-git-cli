# super-git

A friendly, interactive front-end for the [GitHub CLI](https://cli.github.com) (`gh`).
Stop memorizing flags: super-git asks for what it needs, shows you the exact `gh`
command it will run, and gives you a keyboard-driven dashboard for your pull requests.

## Install

Clone the repository and run the installer. It installs anything that is missing
(a C linker, [Rust](https://rustup.rs) and the [GitHub CLI](https://cli.github.com)),
builds super-git, offers to log you in to GitHub, and tells you how to get started.
It asks before installing anything.

**Linux / macOS**

```sh
git clone <repo-url> super-git
cd super-git
./install.sh            # add --yes to skip the questions, --no-auth to skip GitHub login
```

**Windows** (PowerShell)

```powershell
git clone <repo-url> super-git
cd super-git
powershell -ExecutionPolicy Bypass -File .\install.ps1    # -Yes, -NoAuth
```

The installer supports apt, dnf, yum, pacman, zypper, apk and Homebrew on Linux and macOS,
and winget, scoop or Chocolatey on Windows. To update later, run `super-git --update`.
To uninstall: `cargo uninstall super-git`.

Already have Rust and `gh`? `cargo install --path .` works too. Then run
`super-git doctor` to check your setup.

## Usage

```sh
super-git                    # open the dashboard
super-git pr list            # list open PRs   (-f mine | review, -L 50)
super-git pr new             # open a PR; prompts for base, title, reviewers…
super-git pr checkout        # fuzzy-pick a PR and check it out (alias: co)
super-git pr view [N] --web  # show a PR in the terminal or browser
super-git pr merge           # pick a PR, a merge method and branch cleanup
super-git pr checks [N]      # CI checks, failing first (--watch to follow until done)
super-git pr diff [N]        # the changes, in a pager (--name-only for just the files)
super-git pr review [N]      # approve, request changes, or comment (--approve, --request-changes, --comment)
super-git pr comment [N]     # press e to write it in $EDITOR
```

Issues:

```sh
super-git issue list -f assigned   # -f open | assigned | created | closed, -l LABEL
super-git issue new                # title, description, labels (pick from the repo's), assign yourself
super-git issue view [N]           # with comments (--web for the browser)
super-git issue comment [N]        # press e to write the comment in $EDITOR
super-git issue close [N]          # asks why (completed / not planned) and for a closing comment
super-git issue reopen [N]
```

Longer text (issue and PR descriptions, comments) can be written in your editor: press `e`
at the prompt to open `$EDITOR` (e.g. nvim) on a Markdown file, or Enter to skip.

Repositories:

```sh
super-git repo new             # publish this folder (git init + first commit + push), or create an empty repo
super-git repo clone           # pick one of your repos, or search all of GitHub
super-git repo fork [OWNER/NAME]   # fork the current repo (adds a remote) or another one
super-git repo list [OWNER]    # -f all | sources | forks
super-git repo view [OWNER/NAME] --web
```

`repo new` suggests a name from the folder, lets you pick an owner (you or one of your
organizations), visibility and description, and when publishing offers a `.gitignore`
template matching the project (Rust, Node, Go, Python, …) before the first commit.
For an empty repository it can add a README, `.gitignore` and license, and clone it.

GitHub Actions:

```sh
super-git run list -f failed   # recent runs (-f recent | failed | running, -b BRANCH, -w WORKFLOW)
super-git run view [ID] --failed   # jobs and steps, or the failed steps' logs (--log, --web)
super-git run watch            # pick a running workflow and follow it live
super-git run rerun            # rerun a run; asks whether to rerun only the failed jobs
super-git run cancel           # cancel a run in progress
super-git workflow run         # start a workflow: pick it, pick a branch, fill in its inputs
super-git workflow list
```

(`run` is also available as `actions` or `runs`, and `workflow` as `wf`.)

Anything you pass as a flag is not asked for, so the same commands work in scripts:

```sh
super-git pr new --title "Add login" --base main --reviewer alice,bob --draft --no-prompt --yes
```

### Updating

```sh
super-git --update         # install the latest version from GitHub, if there is one
super-git update --check   # only check
```

super-git compares the commit it was built from with `main` on GitHub, lists
what is new, and reinstalls with `cargo install --git` after you confirm.

### Multiple GitHub accounts

If `gh` is logged in to more than one account, super-git asks which one to use
before the dashboard or any `pr` command, with the active account preselected,
and switches with `gh auth switch`. To skip the question, pass
`--account LOGIN` (or set `SUPER_GIT_ACCOUNT`). Switch at any time with
`super-git account [LOGIN]`, or press `a` in the dashboard. `super-git doctor`
lists every account.

`--dry-run` prints the `gh` command without running it. `-R OWNER/REPO` (or
`GH_REPO`) targets another repository.

### Dashboard keys

The dashboard has four sections: **Pull requests**, **Issues**, **Actions** and **Repos**. Navigation uses Vim motions
(arrow keys also work).
While runs are queued or in progress, the Actions list refreshes itself every 10 seconds.

| Key | Everywhere |
| --- | --- |
| `h` / `l` | Switch section |
| `j` / `k` | Move down / up |
| `gg` / `G` | First / last |
| `Ctrl-d` / `Ctrl-u` | Half a page down / up |
| `Enter` | Toggle the details pane (PR description, or a run's jobs and failed steps) |
| `Tab`, number keys | Switch list (e.g. Open / Assigned to me / Created by me / Closed for issues) |
| `r` | Refresh |
| `a` | Switch GitHub account |
| `?` | Help |
| `q`, `Esc` | Quit |

| Key | Pull requests | Issues | Actions | Repos |
| --- | --- | --- | --- | --- |
| `c` | Check out the branch | Comment | | Clone into the current folder |
| `m` | Merge (asks for method) | | | |
| `d` | Diff, in a pager | | | |
| `R` | Review: approve / request changes / comment | | | |
| `C` | Comment | | | |
| `v` | View in the terminal | View with comments | View jobs and steps | Show the README |
| `L` | | | Logs (only the failed steps, if it failed) | |
| `w` | Watch checks until they finish | | Watch live | |
| `e` | | | Rerun (asks: failed jobs only, or all) | |
| `x` | | Close (or reopen if closed) | Cancel (while running) | |
| `n` | | New issue | | |
| `o` | Open in the browser | Open in the browser | Open in the browser | Open in the browser |

## Development

```sh
cargo fmt
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test
```

The code is split into `gh` (typed command builders and a `Runner` trait around
the `gh` process, faked in tests), `commands` (prompt-driven one-shot commands),
`tui` (state in `app.rs`, rendering in `ui.rs`) and `cli` (clap definitions).
