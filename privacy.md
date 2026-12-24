# Privacy

*Sloppy Balloon, on every platform (Linux, Windows, iPhone, iPad, Mac). Last changed: 24 December 2026.*

Sloppy Balloon is a chat app for IRC, The Lounge and Matrix. It has no server of its own,
no accounts with us, no analytics, no advertising and no tracking. We do not receive your
messages, your contacts or anything else you do in the app.

## What stays on your device

- **Settings:** your networks, channels, appearance and choices. They are kept in the
  app's own folder on your device.
- **Passwords and sessions:** they are kept in your system's password store (the Keychain
  on Apple devices, the Credential Manager on Windows, the keyring on Linux).
- **Matrix keys and messages:** the Matrix keys and cache are kept on your device,
  encrypted with a key from the password store.
- **Logs:** when you turn on logging (it is off by default), conversations are written to
  files on your device.

Removing a network removes its settings and secrets. Removing the app removes the rest.

## What goes to servers you choose

The app connects only to the servers you add yourself: IRC servers, your The Lounge
server and your Matrix homeserver. What you send and receive there is handled by those
servers, under their own rules and privacy policies. Your messages, your nickname and your
IP address are visible to them, as with any chat app.

Some features contact other servers, and only when you use them:

- **Link and image previews** (off by default) fetch the linked page or picture from the
  site it is on. That site sees your IP address.
- **Sending a file** on plain IRC puts it on a public file host (catbox.moe or Litterbox,
  as you choose in the settings) and puts the link in the message. Anyone with the link
  can open the file. On The Lounge and Matrix, files go to your own server.
- **Logging in to Matrix in the browser** opens your homeserver's login page in the
  system's browser sheet.
- **Reporting a message** on Matrix sends it, with your reason, to the administrators of
  your homeserver.

Notifications are made on your device; no push service of ours is involved.

## Children

The app is not aimed at children. Public chat networks can contain content that is not
suitable for them.

## Your data and your rights

We hold no data about you, so there is nothing for us to show, correct or delete. For data
held by a chat server, ask its administrators. To remove everything the app keeps on your
device, remove the networks or the app.

## Contact

Questions about privacy: open an issue at
<https://github.com/sebastius/SloppyBalloon/issues>.

If this statement changes, the new version is published here, with its date.
