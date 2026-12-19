#!/bin/sh
# The Lounge for the test setup: the first time, take the configuration and the user from
# /seed; after that The Lounge keeps its own (sessions, logs) in its volume.
set -e
H=/var/opt/thelounge
mkdir -p "$H/users"
[ -f "$H/config.js" ] || cp /seed/config.js "$H/config.js"
[ -f "$H/users/tester.json" ] || cp /seed/users/tester.json "$H/users/tester.json"
exec thelounge start
