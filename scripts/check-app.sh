#!/usr/bin/env bash
# Compile-check the UI crate (`cargo check -p forge-app`) on Linux.
#
# New `libc` versions no longer export ENOATTR, which breaks the `xattr` dependency. If the plain
# check fails, this retries against a throwaway patched copy of xattr (outside the repo) and always
# leaves Cargo.lock as committed. See README, "Build and test notes".
set -euo pipefail
cd "$(dirname "$0")/.."

if cargo check -p forge-app "$@"; then
  exit 0
fi

echo "plain check failed; retrying with the xattr ENOATTR workaround" >&2
cargo fetch --locked >/dev/null
src=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/xattr-0.2.3 | head -n1)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"; git checkout -- Cargo.lock 2>/dev/null || true' EXIT
cp -r "$src" "$tmp/xattr"
sed -i 's/::libc::ENOATTR/::libc::ENODATA/' "$tmp/xattr/src/sys/mod.rs"
cargo check -p forge-app "$@" --config "patch.crates-io.xattr.path=\"$tmp/xattr\""
