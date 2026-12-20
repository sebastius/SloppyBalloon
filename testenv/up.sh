#!/bin/sh
# Start the test setup (in the background); `testenv/up.sh logs` follows the bots.
cd "$(dirname "$0")"
if command -v podman-compose >/dev/null; then C="podman-compose"; else C="docker compose"; fi
case "$1" in
  logs) exec $C -p balloon-test logs -f "${2:-bots}" ;;
  down) exec $C -p balloon-test down ;;
  reset) $C -p balloon-test down -v; exit ;;
esac
$C -p balloon-test up -d
cat <<'TXT'

Sloppy Balloon test setup:
  BalloonTest (Ergo)            irc://127.0.0.1:16667   TLS 127.0.0.1:16697 (self-made certificate)
  ClassicTest (InspIRCd+Anope)  irc://127.0.0.1:26667   TLS 127.0.0.1:26697 (self-made certificate)
  The Lounge                    http://127.0.0.1:19000  user tester, password tester
  Matrix: Synapse               http://127.0.0.1:18008  (balloon.test, logins via MAS :18080)
  Matrix: Continuwuity          http://127.0.0.1:18448  (classic.test)
                                user tester, password tester on both
  Channels and rooms #test #comics #lobby with bots; say !help to them.

  testenv/up.sh logs    follow the bots (logs matrix-bots: the Matrix ones)
  testenv/up.sh down    stop (keeps accounts and history)
  testenv/up.sh reset   stop and forget everything
TXT
