#!/bin/sh
# For the Mac: reach the test setup on the Linux machine as if it ran here, on the same
# 127.0.0.1 ports (the Matrix logins through MAS need exactly those addresses).
#   testenv/tunnel.sh user@linux-host        stays in front; Ctrl+C closes it
# The setup's own state: ssh user@linux-host balloon/testenv/up.sh status
[ -n "$1" ] || { echo "usage: $0 user@host" >&2; exit 1; }
F=""
for p in 16667 16697 26667 26697 19000 18008 18080 18448; do
  F="$F -L 127.0.0.1:$p:127.0.0.1:$p"
done
echo "Test setup through $1 on 127.0.0.1 (Ctrl+C to stop)"
# shellcheck disable=SC2086
exec ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 $F "$1"
