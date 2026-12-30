#!/bin/bash
# Installs what is missing on macOS, builds, then runs jp-video-sub.
#
#   ./start-mac.sh                   write .srt and .txt for the file in video/
#   ./start-mac.sh path/to/a.mp4     do it for a file somewhere else
#   ./start-mac.sh --setup           only install and build
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
APP="$ROOT/target/release/jp-video-sub"
MIN_RUST_MINOR=89 # Rust 1.89

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
die() { printf '\n❌ %s\n' "$*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

rust_ok() {
  has cargo && has rustc || return 1
  local version major minor
  version="$(rustc --version 2>/dev/null | awk '{print $2}')"
  major="${version%%.*}"
  minor="${version#*.}"
  minor="${minor%%.*}"
  [[ "$major" =~ ^[0-9]+$ && "$minor" =~ ^[0-9]+$ ]] || return 1
  (( major > 1 || (major == 1 && minor >= MIN_RUST_MINOR) ))
}

load_brew() {
  local brew
  for brew in /opt/homebrew/bin/brew /usr/local/bin/brew; do
    if [[ -x "$brew" ]]; then
      eval "$("$brew" shellenv)"
      return
    fi
  done
}

need_brew() {
  has brew && return
  say "🍺 Installing Homebrew (it will ask for your Mac password)..."
  local installer
  installer="$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)" \
    || die "Cannot download Homebrew. Check the network and run this again."
  /bin/bash -c "$installer"
  load_brew
  has brew || die "Homebrew was not installed. See the error above and run this again."
}

install_dependencies() {
  # C++ compiler, needed to build CTranslate2.
  if ! xcode-select -p >/dev/null 2>&1; then
    say "🛠  Installing Xcode Command Line Tools: click Install in the window that just opened..."
    xcode-select --install >/dev/null 2>&1 || true
    until xcode-select -p >/dev/null 2>&1; do sleep 5; done
  fi

  local missing=()
  has ffmpeg && has ffprobe || missing+=(ffmpeg)
  has cmake || missing+=(cmake)
  if ! rust_ok; then
    if has rustup; then
      say "🦀 Updating Rust..."
      rustup update stable
      rustup default stable
    else
      missing+=(rust)
    fi
  fi

  if (( ${#missing[@]} )); then
    need_brew
    say "📦 Installing ${missing[*]}..."
    brew install "${missing[@]}"
    hash -r
  fi

  has ffmpeg && has ffprobe || die "ffmpeg not found after installing it."
  has cmake || die "cmake not found after installing it."
  rust_ok || die "Rust 1.$MIN_RUST_MINOR or newer is required, found: $(rustc --version 2>/dev/null || echo 'none'). Try: brew upgrade rust"
}

[[ "$(uname -s)" == Darwin ]] || die "This script is for macOS only."

# A terminal opened before the install does not have Homebrew and cargo in PATH.
has brew || load_brew
[[ -d "$HOME/.cargo/bin" ]] && export PATH="$HOME/.cargo/bin:$PATH"

install_dependencies

mkdir -p "$ROOT/video"

say "🔨 Building (the first time takes a few minutes)..."
cargo build --release --locked --manifest-path "$ROOT/Cargo.toml" --target-dir "$ROOT/target"

if [[ "${1:-}" == --setup ]]; then
  say "✅ Done. Put a file in video/ and run ./start-mac.sh"
  exit 0
fi

if (( $# )); then
  exec "$APP" "$@"
fi
cd "$ROOT"
exec "$APP"
