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
and winget, scoop or Chocolatey on Windows. To update, `git pull` and run it again.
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
```

Anything you pass as a flag is not asked for, so the same commands work in scripts:

```sh
super-git pr new --title "Add login" --base main --reviewer alice,bob --draft --no-prompt --yes
```

`--dry-run` prints the `gh` command without running it. `-R OWNER/REPO` (or
`GH_REPO`) targets another repository.

### Dashboard keys

| Key | Action |
| --- | --- |
| `j`/`k`, `↓`/`↑`, `g`/`G` | Move |
| `Enter` | Toggle the details pane |
| `Tab`, `1`–`3` | Open / Mine / Needs my review |
| `c` | Check out the branch |
| `v` / `o` | View in the terminal / open in the browser |
| `m` | Merge (asks for method and confirmation) |
| `r` | Refresh |
| `?` | Help |
| `q`, `Esc` | Quit |

## Development

```sh
cargo fmt
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test
```

The code is split into `gh` (typed command builders and a `Runner` trait around
the `gh` process, faked in tests), `commands` (prompt-driven one-shot commands),
`tui` (state in `app.rs`, rendering in `ui.rs`) and `cli` (clap definitions).
