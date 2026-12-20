# Test setup

Two IRC networks with services, a The Lounge, and bots that keep the channels busy: everything
Sloppy Balloon talks to, on your own computer. It needs podman with podman-compose (or Docker
with docker compose).

    testenv/up.sh          start (in the background)
    testenv/up.sh logs     follow the bots
    testenv/up.sh down     stop; accounts and history stay
    testenv/up.sh reset    stop and forget everything

| What | Address | Notes |
|---|---|---|
| BalloonTest: Ergo | `127.0.0.1:16667`, TLS `16697` | NickServ, ChanServ, SASL, history, IRCv3 built in |
| ClassicTest: InspIRCd 4 + Anope 2 | `127.0.0.1:26667`, TLS `26697` | the classic combination, with OperServ, BotServ, ... |
| The Lounge 4 | `http://127.0.0.1:19000` | user `tester`, password `tester`, on both networks |
| Matrix: Synapse | `http://127.0.0.1:18008` | server `balloon.test`; logins (password and browser) through MAS at `http://127.0.0.1:18080` |
| Matrix: Continuwuity | `http://127.0.0.1:18448` | server `classic.test`; password logins, registration token `balloontest` |

The TLS certificates are made up on the spot: turn off "check the certificate" for them.
The servers' operator is `admin` / `testoper`. Everything listens on 127.0.0.1 only, and every
password here is made up: this is not a setup for a real server.

## The bots

Six bots on each network (alice, bob, carol, dave, erin, frank) in `#test`, `#comics` and
`#lobby`. They register with NickServ and log in with SASL; alice registers the channels with
ChanServ and is their operator. About every six seconds something happens in each channel:
talk (with colours, bold, links, emoji and other scripts, long lines, latin-1 text), actions,
notices, nick changes, parts and joins, quits, away, topics, voice and op, kicks and bans, and
CTCPs.

Talk to them in a channel or in private:

    !help         what the bots can do
    !op, !voice   ops or voice for you
    !kick, !ban   a bot kicks you, or bans you for 20 seconds
    !flood N      N lines quickly (at most 50)
    !topic TEXT   set the topic
    !colours      a line in every colour
    !quiet        the bots stop talking in this channel; !busy wakes them
    !pm           a bot opens a private conversation with you

A bot whose name you mention answers you. The settings (networks, number of bots, pace) are in
`compose.yml`, under `bots`.

## The Matrix bots

On both Matrix servers the same six bots, and the account `tester` / `tester`, are in a space
*Balloon Test* with the rooms `#test`, `#comics` and `#lobby`; alice also has a private
conversation with tester. Besides talk, actions and notices they use what Matrix has and IRC
hasn't: edits, replies, reactions, deleted messages, threads, typing, formatted text, display
names. Say `!help` in a room; `testenv/up.sh logs matrix-bots` follows them. The pace is
`MATRIX_PACE` in `compose.yml`.
