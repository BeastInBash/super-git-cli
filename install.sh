#!/usr/bin/env bash
# Installs super-git from this repository, along with anything it needs:
# a C linker, the Rust toolchain (via rustup) and the GitHub CLI (gh).
#
# Usage: ./install.sh [--yes] [--no-auth]
#
# Supports Linux (apt, dnf, yum, pacman, zypper, apk, or Homebrew) and macOS.
# On Windows, use install.ps1 instead.

set -euo pipefail

readonly MIN_RUST="1.88.0"
REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly REPO_DIR

ASSUME_YES=0
SKIP_AUTH=0
INSTALLED=()   # what this run installed, for the summary

# ── output ────────────────────────────────────────────────────────────────

if [[ -t 1 ]]; then
  BOLD=$'\e[1m' DIM=$'\e[2m' RED=$'\e[31m' GREEN=$'\e[32m' YELLOW=$'\e[33m' CYAN=$'\e[36m' RESET=$'\e[0m'
else
  BOLD="" DIM="" RED="" GREEN="" YELLOW="" CYAN="" RESET=""
fi

step() { printf '\n%s==>%s %s%s%s\n' "$CYAN" "$RESET" "$BOLD" "$*" "$RESET"; }
ok()   { printf '  %s✓%s %s\n' "$GREEN" "$RESET" "$*"; }
info() { printf '  %s\n' "$*"; }
warn() { printf '  %s!%s %s\n' "$YELLOW" "$RESET" "$*"; }
die()  { printf '\n%s✗ %s%s\n' "$RED" "$*" "$RESET" >&2; exit 1; }

usage() {
  cat <<EOF
Install super-git and everything it needs.

Usage: ./install.sh [options]

Options:
  -y, --yes      Install missing dependencies without asking
      --no-auth  Skip the GitHub login step
  -h, --help     Show this help
EOF
}

# ── helpers ───────────────────────────────────────────────────────────────

has() { command -v "$1" >/dev/null 2>&1; }

# Asks a yes/no question (default yes). Without a terminal, only --yes says yes.
confirm() {
  ((ASSUME_YES)) && return 0
  [[ -t 0 ]] || die "$1 Re-run with --yes to allow this without a prompt."
  local answer
  read -r -p "  $1 [Y/n] " answer
  [[ -z "$answer" || "$answer" =~ ^[Yy] ]]
}

# Runs a command as root, through sudo when needed.
as_root() {
  if [[ $EUID -eq 0 ]]; then
    "$@"
  elif has sudo; then
    sudo "$@"
  else
    die "Root access is needed to run: $*  (install sudo or run as root)"
  fi
}

# Prints the system package manager, or nothing if none is supported.
package_manager() {
  local pm
  for pm in apt-get dnf yum pacman zypper apk brew; do
    if has "$pm"; then
      echo "$pm"
      return
    fi
  done
}

# Installs system packages, mapping one logical name per package manager.
# Usage: pkg_install <apt> <dnf/yum> <pacman> <zypper> <apk> <brew>
pkg_install() {
  local pm
  pm="$(package_manager)"
  case "$pm" in
    apt-get) as_root apt-get update -qq && as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$1" ;;
    dnf)     as_root dnf install -y -q "$2" ;;
    yum)     as_root yum install -y -q "$2" ;;
    pacman)  as_root pacman -S --needed --noconfirm "$3" ;;
    zypper)  as_root zypper --non-interactive install "$4" ;;
    apk)     as_root apk add --no-cache "$5" ;;
    brew)    brew install "$6" ;;
    *)       return 1 ;;
  esac
}

version_at_least() {
  [[ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" == "$2" ]]
}

# ── steps ─────────────────────────────────────────────────────────────────

check_platform() {
  step "Checking your system"
  case "$(uname -s)" in
    Linux)  OS="linux" ;;
    Darwin) OS="macos" ;;
    MINGW* | MSYS* | CYGWIN*) die "On Windows, run install.ps1 in PowerShell instead." ;;
    *) die "Unsupported operating system: $(uname -s)" ;;
  esac
  ok "$(uname -s) $(uname -m)${PM:+, package manager: $PM}"
  if [[ -z "$PM" ]]; then
    warn "No supported package manager found; missing tools must be installed by hand."
  fi
}

ensure_downloader() {
  has curl && return
  step "Installing curl"
  confirm "curl is needed to download Rust. Install it?" || die "curl is required."
  pkg_install curl curl curl curl curl curl || die "Could not install curl; please install it and re-run."
  INSTALLED+=("curl")
  ok "curl installed"
}

ensure_linker() {
  if has cc || has gcc || has clang; then
    return
  fi
  step "Installing a C compiler and linker (needed to build Rust programs)"
  if [[ "$OS" == "macos" ]]; then
    xcode-select --install >/dev/null 2>&1 || true
    die "Finish installing the Xcode Command Line Tools in the window that opened, then re-run ./install.sh"
  fi
  confirm "Install build tools (gcc)?" || die "A C linker is required to build super-git."
  pkg_install build-essential gcc base-devel gcc build-base gcc \
    || die "Could not install a C compiler; please install gcc and re-run."
  INSTALLED+=("C build tools")
  ok "Build tools installed"
}

ensure_rust() {
  step "Checking Rust"
  # rustup may be installed but not on this shell's PATH yet.
  local cargo_bin="${CARGO_HOME:-$HOME/.cargo}/bin"
  if ! has cargo && [[ -x "$cargo_bin/cargo" ]]; then
    export PATH="$cargo_bin:$PATH"
  fi

  if ! has cargo; then
    info "Rust is not installed. It will be installed with rustup (https://rustup.rs) into ~/.cargo."
    confirm "Install Rust?" || die "Rust is required to build super-git."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
      | sh -s -- -y --profile minimal
    export PATH="$cargo_bin:$PATH"
    has cargo || die "Rust was installed but cargo is not on PATH; open a new terminal and re-run."
    INSTALLED+=("Rust $(rustc --version | cut -d' ' -f2)")
  fi

  local version
  version="$(rustc --version | cut -d' ' -f2)"
  if ! version_at_least "$version" "$MIN_RUST"; then
    if has rustup; then
      info "Rust $version is older than the required $MIN_RUST; updating."
      rustup update stable --no-self-update >/dev/null
      version="$(rustc --version | cut -d' ' -f2)"
    else
      die "Rust $version is too old (need $MIN_RUST+). Update it with your package manager, or install rustup."
    fi
  fi
  ok "Rust $version"
}

install_gh_apt() {
  # Debian/Ubuntu: the distro package is often outdated, so use GitHub's own repository.
  # See https://github.com/cli/cli/blob/trunk/docs/install_linux.md
  local keyring=/etc/apt/keyrings/githubcli-archive-keyring.gpg
  as_root mkdir -p -m 755 /etc/apt/keyrings
  curl -fsSL https://cli.github.com/packages/githubcli-archive-keyring.gpg \
    | as_root tee "$keyring" >/dev/null
  as_root chmod go+r "$keyring"
  echo "deb [arch=$(dpkg --print-architecture) signed-by=$keyring] https://cli.github.com/packages stable main" \
    | as_root tee /etc/apt/sources.list.d/github-cli.list >/dev/null
  as_root apt-get update -qq
  as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq gh
}

ensure_gh() {
  step "Checking the GitHub CLI (gh)"
  if ! has gh; then
    info "super-git drives the GitHub CLI, which is not installed."
    confirm "Install gh?" || die "gh is required. See https://cli.github.com for install options."
    case "$PM" in
      apt-get) install_gh_apt ;;
      pacman)  pkg_install - - github-cli - - - ;;
      apk)     pkg_install - - - - github-cli - ;;
      "")      die "Install gh from https://cli.github.com, then re-run ./install.sh" ;;
      *)       pkg_install gh gh gh gh gh gh ;;
    esac || die "Could not install gh; see https://cli.github.com and re-run ./install.sh"
    has gh || die "gh was installed but is not on PATH; open a new terminal and re-run."
    INSTALLED+=("GitHub CLI")
  fi
  ok "$(gh --version | head -n1)"
}

install_super_git() {
  step "Building and installing super-git (the first build takes a minute or two)"
  cargo install --path "$REPO_DIR" --locked --force
  BIN_DIR="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin"
  [[ -x "$BIN_DIR/super-git" ]] || die "Build finished but $BIN_DIR/super-git is missing."
  ok "$("$BIN_DIR/super-git" --version) → $BIN_DIR/super-git"
}

ensure_auth() {
  if ((SKIP_AUTH)); then
    gh auth status >/dev/null 2>&1 && AUTH_OK=1
    return 0
  fi
  step "Checking your GitHub login"
  if gh auth status >/dev/null 2>&1; then
    ok "Logged in to GitHub"
    AUTH_OK=1
    return
  fi
  if [[ -t 0 ]] && confirm "You are not logged in to GitHub. Log in now?"; then
    gh auth login && AUTH_OK=1 && ok "Logged in to GitHub"
  else
    warn "Skipped. Run 'gh auth login' before using super-git."
  fi
}

# Prints how to put $BIN_DIR on PATH for the user's shell, if it is not already.
path_hint() {
  case ":$PATH:" in *":$BIN_DIR:"*) return ;; esac
  local shell_name
  shell_name="$(basename "${SHELL:-sh}")"
  printf '\n  %sAdd super-git to your PATH%s (then open a new terminal):\n' "$YELLOW" "$RESET"
  case "$shell_name" in
    fish) printf '    fish_add_path %s\n' "$BIN_DIR" ;;
    zsh)  printf "    echo 'export PATH=\"%s:\$PATH\"' >> ~/.zshrc\n" "$BIN_DIR" ;;
    bash) printf "    echo 'export PATH=\"%s:\$PATH\"' >> ~/.bashrc\n" "$BIN_DIR" ;;
    *)    printf '    export PATH="%s:$PATH"\n' "$BIN_DIR" ;;
  esac
}

print_summary() {
  local line="────────────────────────────────────────────────────────────"
  printf '\n%s%s%s\n' "$GREEN" "$line" "$RESET"
  printf '  %s✓ super-git is installed!%s\n' "$BOLD$GREEN" "$RESET"
  printf '%s%s%s\n' "$GREEN" "$line" "$RESET"
  if ((${#INSTALLED[@]})); then
    printf '\n  Also installed: %s\n' "$(IFS=,; echo "${INSTALLED[*]}" | sed 's/,/, /g')"
  fi
  path_hint
  if ((!AUTH_OK)); then
    printf '\n  %sLog in to GitHub first:%s\n    gh auth login\n' "$YELLOW" "$RESET"
  fi
  cat <<EOF

  ${BOLD}Get started${RESET} (inside any GitHub repository):
    super-git              ${DIM}# open the pull request dashboard${RESET}
    super-git pr new       ${DIM}# open a PR, step by step${RESET}
    super-git pr checkout  ${DIM}# pick a PR and check it out${RESET}
    super-git doctor       ${DIM}# check your setup${RESET}
    super-git --help       ${DIM}# everything else${RESET}

  ${DIM}Update: git pull && ./install.sh    Uninstall: cargo uninstall super-git${RESET}

EOF
}

main() {
  while (($#)); do
    case "$1" in
      -y | --yes) ASSUME_YES=1 ;;
      --no-auth)  SKIP_AUTH=1 ;;
      -h | --help) usage; exit 0 ;;
      *) usage >&2; die "Unknown option: $1" ;;
    esac
    shift
  done

  printf '%sInstalling super-git%s from %s\n' "$BOLD" "$RESET" "$REPO_DIR"
  PM="$(package_manager)"
  AUTH_OK=0
  check_platform
  ensure_downloader
  ensure_linker
  ensure_rust
  ensure_gh
  install_super_git
  ensure_auth
  print_summary
}

main "$@"
