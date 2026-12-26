#!/bin/bash
# Run only on a disposable Xvfb display and session bus.
set -euo pipefail
trap 'echo "GUI check failed at line $LINENO" >&2' ERR
bin=$1
export HOME
HOME=$(mktemp -d)
export XDG_DATA_HOME="$HOME/data" XDG_CONFIG_HOME="$HOME/config" XDG_RUNTIME_DIR="$HOME/run"
export LIBGL_ALWAYS_SOFTWARE=1
mkdir -m 700 "$XDG_RUNTIME_DIR" "$HOME/Тест проекта"
cd "$HOME/Тест проекта"
printf test | gnome-keyring-daemon --unlock --components=secrets >/dev/null
mkfifo requests
"$bin" --mcp <requests >responses 2>errors &
pid=$!
exec 3>requests
wait_for() {
  for _ in {1..250}; do
    if grep -q "\"id\":$1," responses; then return; fi
    sleep .1
  done
  echo "Missing MCP response for $1" >&2
  exit 1
}
ask() {
  echo "Testing prompt $1"
  printf '{"jsonrpc":"2.0","id":%s,"method":"tools/call","params":{"name":"request_secret","arguments":{"name":"TEST","reason":"GUI integration","preferred_storage":"%s","project_path":"%s"}}}\n' "$1" "$2" "$PWD" >&3
  window=$(xdotool search --sync --onlyvisible --all --pid "$pid" --name KeyPls | head -n1)
  xdotool windowfocus --sync "$window"
  sleep 2
  printf '%s' "$3" | xclip -selection clipboard 3>&-
  sleep 1
  xdotool key ctrl+v
  sleep 1
  xdotool key Return
}
ask 10 dotenv 'synthetic-AЖ'
wait_for 10
grep -q '^TEST=synthetic-AЖ$' .env
test "$(stat -c '%a' .env)" = 600
ask 11 dotenv synthetic-B
sleep 3
xdotool key Escape
wait_for 11
grep -q '"cancelled":true' responses
grep -q '^TEST=synthetic-AЖ$' .env
ask 12 linux_secret_service synthetic-C
wait_for 12
test "$(secret-tool lookup service KeyPls username TEST target default)" = synthetic-C
exec 3>&-
wait "$pid"
test ! -s errors
if grep -q synthetic- responses errors; then exit 1; fi
