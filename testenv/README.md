# Test setup

Two IRC networks with services, a The Lounge, and bots that keep the channels busy: everything
Sloppy Balloon talks to, on your own computer. It needs podman with podman-compose (or Docker
with docker compose).

    testenv/up.sh          start (in the background)
    testenv/up.sh logs     follow the bots
    testenv/up.sh down     stop; accounts and history stay
    testenv/up.sh reset    stop and forget everything
    testenv/up.sh status   "free", or who is changing the setup and what

| What | Address | Notes |
|---|---|---|
| BalloonTest: Ergo | `127.0.0.1:16667`, TLS `16697` | NickServ, ChanServ, SASL, history, IRCv3 built in |
| ClassicTest: InspIRCd 4 + Anope 2 | `127.0.0.1:26667`, TLS `26697` | the classic combination, with OperServ, BotServ, ... |
| The Lounge 4 | `http://127.0.0.1:19000` | users `tester` / `tester` and `mac` / `mac`, on both networks |
| Matrix: Synapse | `http://127.0.0.1:18008` | server `balloon.test`; logins (password and browser) through MAS at `http://127.0.0.1:18080` |
| Matrix: Continuwuity | `http://127.0.0.1:18448` | server `classic.test`; password logins, registration token `balloontest` |

The TLS certificates are made up on the spot: turn off "check the certificate" for them.
The servers' operator is `admin` / `testoper`. Everything listens on 127.0.0.1 only, and every
password here is made up: this is not a setup for a real server.

## One setup for two machines

The setup runs on one machine only: the Linux one. The Mac does not run its own (`up.sh`
refuses there), but reaches this one through SSH, on the same 127.0.0.1 ports, so every
address above holds there as well; the Matrix logins through MAS need exactly those.

    testenv/tunnel.sh user@linux-host      on the Mac; stays in front, Ctrl+C closes it

The iPhone simulator uses the Mac's network, so it gets there too; a real iPhone does not.

So that the two do not get in each other's way:

- **Each machine has its own accounts.** Linux uses `tester`, the Mac uses `mac` (password
  `mac`): on both Matrix servers and in The Lounge. On IRC the nicks `tester` and `mac` are
  taken by The Lounge, so straight to IRC the Mac is `mac2`, and Linux uses a nick of its
  own per test (e.g. `ignoretest`). Ignore lists, read
  markers, devices and keys are then each their own. The bots, channels and rooms are shared;
  alice has a private conversation with both. Tests that make accounts of their own give
  them names of their own.
- **Only the Linux machine changes the setup**: starting, stopping, resetting, rebuilding or
  restarting containers. The Mac never does. A change the Mac needs (a bot, a setting, a
  server) goes in a commit to `testenv/`, and the Linux side applies it.
- **A note on the door.** Before doing something that interrupts the setup, the Linux side
  says so with `testenv/up.sh busy WHAT`, and `testenv/up.sh free` afterwards. The Mac looks
  first, before a test run that should not be interrupted:

      ssh user@linux-host balloon/testenv/up.sh status

  "free" means go ahead. A note that is hours old is most likely forgotten: ask.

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

On both Matrix servers the same six bots, and the accounts `tester` / `tester` and `mac` / `mac`, are in a space
*Balloon Test* with the rooms `#test`, `#comics` and `#lobby`; alice also has a private
conversation with each tester. Besides talk, actions and notices they use what Matrix has and IRC
hasn't: edits, replies, reactions, deleted messages, threads, typing, formatted text, display
names. Say `!help` in a room; `testenv/up.sh logs matrix-bots` follows them. The pace is
`MATRIX_PACE` in `compose.yml`.
