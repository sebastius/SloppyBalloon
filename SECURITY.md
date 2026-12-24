# Security

Sloppy Balloon talks to servers and people you do not know, so a security problem in it
matters. Thank you for looking.

## Reporting a problem

Please do not open a public issue for a security problem. Report it privately instead:
on the repository's **Security** tab, choose **Report a vulnerability**. Only the
maintainer sees the report, and you will get an answer there.

Please tell us:

- what the problem is, and what someone could do with it;
- how to make it happen (the protocol, a server or a message that shows it);
- the version of Sloppy Balloon (main menu → About Sloppy Balloon) and the platform.

## What is covered

- the core (`core/`): IRC, The Lounge and Matrix, the comic, uploads, link previews;
- the apps (`app/` for Linux, `apple/` for the iPhone and the Mac);
- the Flatpak and its repository on GitHub Pages, and the release signing.

Only the newest release gets fixes.

## What we do ourselves

- Every change to the crates, and every week, the crates are checked against the RustSec
  advisories with `cargo audit` and `cargo deny`, and their licences and sources with `cargo
  deny` (`.github/workflows/security.yml`, `deny.toml`); Dependabot proposes security updates.
- Every week the code that reads what servers and files send (IRC lines, formatting codes,
  ignore masks, the metadata of pictures to upload) is fuzzed: millions of odd inputs, to
  find what makes it crash or leave a location in (`core/fuzz`, `.github/workflows/fuzz.yml`).
- Passwords and Matrix sessions are kept in the system keyring, not in the settings file.
- Pictures you upload are checked for the place where they were taken, and that is
  removed first unless you say otherwise.
- On Matrix, files go to the room through your own server, encrypted when the room is.
- People can be ignored on every protocol, and Matrix messages can be reported to the
  administrators of your server.
