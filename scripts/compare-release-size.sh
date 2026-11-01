#!/usr/bin/env bash
# Compare zdesk executable sizes for several opt-levels WITHOUT installing
# anything or touching the running user service.
set -euo pipefail
cd "$(dirname "$0")/.."
installed="$HOME/.local/bin/zdesk"
if [[ -x "$installed" ]]; then
  printf 'installed: %s bytes (%s, %s)\n' "$(stat -c %s "$installed")" \
    "$("$installed" --version 2> /dev/null || echo 'unknown version')" "$installed"
fi
for opt in 3 s z; do
  dir="${TMPDIR:-/tmp}/zdesk-size-${opt}-${USER:-user}"
  CARGO_TARGET_DIR="$dir" CARGO_PROFILE_RELEASE_OPT_LEVEL="$opt" \
    cargo build --release --locked --quiet
  printf 'opt-level=%s: %s bytes\n' "$opt" "$(stat -c %s "$dir/release/zdesk")"
done
printf '\nThe shipped profile uses opt-level="s" (Cargo.toml). Check RSS/CPU with\n'
printf 'scripts/benchmark.sh before changing it.\n'
