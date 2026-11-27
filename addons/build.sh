#!/usr/bin/env bash
# Builds an addon to WASM and packs it for "Install from file".
# Usage: addons/build.sh csv-export   →   addons/dist/<id>-<version>.zip
# With ZEIMA_SIGN_KEY=<private key file> ZEIMA_SIGN_KEY_ID=<id> the package is signed too.
set -euo pipefail
cd "$(dirname "$0")/$1"
cargo build --release --target wasm32-unknown-unknown
# An addon that signs in to a service ships with a placeholder client id; whoever
# distributes it puts their own registration in (docs/addons.md, "Accounts").
placeholder=00000000-0000-0000-0000-000000000000
client_id=""
if [ "$1" = microsoft-calendar ]; then
  client_id="${ZEIMA_MICROSOFT_CLIENT_ID:-}"
  if [ -n "$client_id" ] && ! [[ "$client_id" =~ ^[0-9a-fA-F-]{36}$ ]]; then
    echo "ZEIMA_MICROSOFT_CLIENT_ID is not an application (client) id" >&2
    exit 1
  fi
  if [ -z "$client_id" ]; then
    echo "warning: ZEIMA_MICROSOFT_CLIENT_ID is not set; signing in to Microsoft will fail with this package" >&2
  fi
fi
wasm=$(grep -m1 -E '^wasm *=' addon.toml | sed -E 's/.*"(.*)"/\1/')
id=$(grep -m1 -E '^id *=' addon.toml | sed -E 's/.*"(.*)"/\1/')
version=$(grep -m1 -E '^version *=' addon.toml | sed -E 's/.*"(.*)"/\1/')
out=../dist
mkdir -p "$out" target/pack
cp addon.toml target/pack/
if [ -n "$client_id" ]; then
  sed -i.bak "s/$placeholder/$client_id/" target/pack/addon.toml && rm target/pack/addon.toml.bak
fi
cp "target/wasm32-unknown-unknown/release/$wasm" "target/pack/$wasm"
rm -f "$out/$id-$version.zip"
(cd target/pack && zip -q "../../$out/$id-$version.zip" addon.toml "$wasm")
# Sign it when a key is given (docs/addons.md, "Signing and the registry").
if [ -n "${ZEIMA_SIGN_KEY:-}" ]; then
  node ../../scripts/addons.mjs sign "$out/$id-$version.zip" --key "$ZEIMA_SIGN_KEY" --key-id "${ZEIMA_SIGN_KEY_ID:?set ZEIMA_SIGN_KEY_ID}"
fi
echo "$out/$id-$version.zip"
