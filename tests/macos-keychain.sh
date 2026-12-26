#!/bin/bash
# Changes the default keychain only on the disposable GitHub-hosted runner.
set -euo pipefail
[[ "$(uname -s)" == Darwin && "${GITHUB_ACTIONS:-}" == true && "${KEYPLS_RUNNER:-}" == github-hosted ]]
: "${TARGET:?}" "${RUNNER_TEMP:?}" "${KEYPLS_RELEASE_BIN:?}"
[[ -x "$KEYPLS_RELEASE_BIN" ]]
umask 077
dir=$(mktemp -d "$RUNNER_TEMP/keypls.XXXXXXXX")
export KEYPLS_TEMP_KEYCHAIN="$dir/ci.keychain-db"
previous=$(security default-keychain -d user | sed -E 's/^[[:space:]]*"([^"]+)"[[:space:]]*$/\1/')
[[ -f "$previous" ]]
cleanup() {
  status=$?
  trap - EXIT
  security default-keychain -d user -s "$previous" || status=1
  security delete-keychain "$KEYPLS_TEMP_KEYCHAIN" || status=1
  rmdir "$dir" 2>/dev/null || true
  exit "$status"
}
password=$(openssl rand -hex 32)
security create-keychain -p "$password" "$KEYPLS_TEMP_KEYCHAIN"
trap cleanup EXIT
security unlock-keychain -p "$password" "$KEYPLS_TEMP_KEYCHAIN"
unset password
security default-keychain -d user -s "$KEYPLS_TEMP_KEYCHAIN"
cargo test --release --locked --target "$TARGET" --bin keypls storage::macos_tests::keychain_round_trip -- --exact --ignored
[[ -f "$dir/checked" ]]
