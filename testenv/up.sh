#!/bin/sh
# Start the test setup (in the background); `testenv/up.sh logs` follows the bots.
# One machine runs it (the Linux one); the Mac reaches it through testenv/tunnel.sh.
cd "$(dirname "$0")"
NOTE="${XDG_STATE_HOME:-$HOME/.local/state}/balloon-testenv/busy"
if [ "$(uname)" = Darwin ] && [ -z "$BALLOON_TESTENV_HERE" ]; then
  echo "The test setup runs on the Linux machine: use testenv/tunnel.sh <host> to reach it." >&2
  echo "(BALLOON_TESTENV_HERE=1 runs it here after all.)" >&2
  exit 1
fi
if command -v podman-compose >/dev/null; then C="podman-compose"; else C="docker compose"; fi
case "$1" in
  logs) exec $C -p balloon-test logs -f "${2:-bots}" ;;
  status)
    if [ -s "$NOTE" ]; then echo "BUSY: $(cat "$NOTE")"; else echo "free"; fi
    exit ;;
  busy)
    shift
    mkdir -p "$(dirname "$NOTE")"
    echo "$(date '+%Y-%m-%d %H:%M') $(hostname -s): ${*:-busy}" >"$NOTE"
    echo "BUSY: $(cat "$NOTE")"
    exit ;;
  free) rm -f "$NOTE"; echo "free"; exit ;;
  down) exec $C -p balloon-test down ;;
  reset) $C -p balloon-test down -v; exit ;;
esac
$C -p balloon-test up -d
cat <<'TXT'

Sloppy Balloon test setup:
  BalloonTest (Ergo)            irc://127.0.0.1:16667   TLS 127.0.0.1:16697 (self-made certificate)
  ClassicTest (InspIRCd+Anope)  irc://127.0.0.1:26667   TLS 127.0.0.1:26697 (self-made certificate)
  The Lounge                    http://127.0.0.1:19000  users tester/tester and mac/mac
  Matrix: Synapse               http://127.0.0.1:18008  (balloon.test, logins via MAS :18080)
  Matrix: Continuwuity          http://127.0.0.1:18448  (classic.test)
                                users tester/tester and mac/mac on both
  Channels and rooms #test #comics #lobby with bots; say !help to them.

  testenv/up.sh logs        follow the bots (logs matrix-bots: the Matrix ones)
  testenv/up.sh status      is someone changing the setup? ("free" or what they do)
  testenv/up.sh busy WHAT   say you are changing it; testenv/up.sh free when done
  testenv/up.sh down        stop (keeps accounts and history)
  testenv/up.sh reset       stop and forget everything
TXT
