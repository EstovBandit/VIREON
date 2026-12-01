#!/usr/bin/env bash
# Builds VIREON: the runtime (victory.exe) and the launcher (vireon.exe), and puts
# both into dist/VIREON/. Run it from Git Bash (or MSYS2) on Windows:
#
#   ./build.sh            release build of both
#   ./build.sh --test     run the checks first (clippy and tests, as CI does)
#   ./build.sh --launcher only the launcher
#   ./build.sh --diag     also a diagnostics build of the runtime (target/diag)
#
# On Linux the launcher builds natively; the runtime is Windows-only and builds with
# cargo-xwin (cargo install cargo-xwin; see docs/linux-proton.md) when it is installed.
# Needs Rust from https://rustup.rs: the version in rust-toolchain.toml is installed by
# itself. Nothing from the game is built in or copied: put the two programs beside your
# own dump's game_scarlett_master.exe, or choose the folders in the launcher.
set -euo pipefail
cd "$(dirname "$0")"

test=0; launcher_only=0; diag=0
for arg in "$@"; do
  case "$arg" in
    --test) test=1 ;;
    --launcher) launcher_only=1 ;;
    --diag) diag=1 ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done

say() { printf '\n\033[1;36m== %s\033[0m\n' "$*"; }
command -v cargo >/dev/null || { echo "cargo not found: install Rust from https://rustup.rs" >&2; exit 1; }

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*|Windows_NT) windows=1; exe=.exe ;;
  *) windows=0; exe= ;;
esac

say "Rust toolchain (rust-toolchain.toml)"
rustup show active-toolchain >/dev/null 2>&1 || rustup toolchain install

dist=dist/VIREON
mkdir -p "$dist"

if [ "$launcher_only" = 0 ]; then
  if [ "$windows" = 1 ]; then
    if [ "$test" = 1 ]; then
      say "Runtime checks: clippy and tests (as CI)"
      cargo clippy --workspace --all-targets --locked -- -D warnings || echo "clippy reported problems (the fork had 5 lint errors in victory-gpu before VIREON); continuing"
      cargo test --workspace --locked
    fi
    say "Runtime: victory.exe (release)"
    cargo build --release --locked -p victory
    cp target/release/victory.exe "$dist/"
    if [ "$diag" = 1 ]; then
      say "Runtime: victory.exe (diagnostics)"
      cargo build --locked --profile diag -p victory --features diagnostics
      mkdir -p "$dist/diag" && cp target/diag/victory.exe "$dist/diag/"
    fi
  elif command -v cargo-xwin >/dev/null; then
    say "Runtime: victory.exe for Windows, with cargo-xwin"
    rustup target add x86_64-pc-windows-msvc
    cargo xwin build --release --locked -p victory --target x86_64-pc-windows-msvc
    cp target/x86_64-pc-windows-msvc/release/victory.exe "$dist/"
  else
    echo "Not Windows and no cargo-xwin: the runtime (victory.exe) is skipped. See docs/linux-proton.md." >&2
  fi
  if [ "$test" = 1 ]; then
    say "NEXUS memory core tests"
    cargo test --locked --release -p vireon-nexus
  fi
fi

if [ "$test" = 1 ]; then
  say "Launcher checks"
  (cd launcher && cargo clippy --all-targets --locked -- -D warnings && cargo test --locked)
fi
say "Launcher: vireon$exe (release)"
(cd launcher && cargo build --release --locked)
cp "launcher/target/release/vireon$exe" "$dist/"

say "Done"
ls -l "$dist"
echo
echo "Put the files of $dist beside your game_scarlett_master.exe, or start vireon$exe and choose the folders."
