#!/usr/bin/env bash
# Pins/checks the tools the GitHub workflows install with their setup actions (docs/jenkins.md).
# Usage: bash ci/jenkins/tools.sh <check> [<check> ...]
#   node          Node 24 is on PATH
#   bun           bun is on PATH
#   java          Maven runs on Java 21
#   rust          latest stable toolchain with rustfmt, clippy and the wasm32 target
#   rust-aarch64  the same, plus aarch64-apple-darwin
#   wasm-bindgen  wasm-bindgen CLI 0.2.100
#   cargo-audit   latest cargo-audit
#   linux-deps    the Tauri system libraries (installed on the agent, not by the build)
set -euo pipefail

WASM_BINDGEN_VERSION=0.2.100

fail() { echo "ERROR: $*" >&2; exit 1; }

# rustup and cargo install are not safe to run twice at once on one machine (parallel stages). macOS has no flock.
locked() {
  if command -v flock >/dev/null; then flock "$HOME/.zeima-ci-rustup.lock" "$@"; else "$@"; fi
}

rust() {
  locked rustup toolchain install stable --profile minimal --no-self-update \
    --component rustfmt --component clippy --target wasm32-unknown-unknown "$@"
}

for check in "$@"; do
  case "$check" in
    node)
      v=$(node --version)
      [[ "$v" == v24.* ]] || fail "Node 24 is required, found $v"
      echo "node $v" ;;
    bun) echo "bun $(bun --version)" ;;
    java)
      out=$(mvn -version)
      echo "$out"
      grep -Eq '^Java version: 21([.,+]|$)' <<<"$out" || fail "Maven must run on Java 21 (set JAVA_HOME on the agent)" ;;
    rust) rust ;;
    rust-aarch64) rust --target aarch64-apple-darwin ;;
    wasm-bindgen)
      if [[ "$(wasm-bindgen --version 2>/dev/null || true)" != "wasm-bindgen $WASM_BINDGEN_VERSION" ]]; then
        locked cargo +stable install wasm-bindgen-cli --version "$WASM_BINDGEN_VERSION" --locked --force
      fi
      [[ "$(wasm-bindgen --version)" == "wasm-bindgen $WASM_BINDGEN_VERSION" ]] ||
        fail "another wasm-bindgen comes before ~/.cargo/bin on PATH"
      wasm-bindgen --version ;;
    cargo-audit)
      # A no-op when the newest version is already installed.
      locked cargo +stable install cargo-audit --locked
      cargo audit --version ;;
    linux-deps)
      pkg-config --exists webkit2gtk-4.1 ayatana-appindicator3-0.1 librsvg-2.0 ||
        fail "Tauri system libraries are missing on this agent (docs/jenkins.md, 'Linux agent')"
      [[ -e /usr/include/xdo.h ]] || fail "libxdo-dev is missing on this agent" ;;
    *) fail "unknown check: $check" ;;
  esac
done
