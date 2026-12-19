# Sloppy Balloon for the iPhone (and later the Mac)

Work in progress. So far: the shared core as a Swift package.

## Building the core

On a Mac with Xcode (App Store) and Rust (https://rustup.rs):

```sh
git clone https://github.com/sebastius/SloppyBalloon.git
cd SloppyBalloon
tools/build-apple.sh --debug     # or without --debug for an optimised build
cd apple/BalloonCore && swift test
```

`apple/BalloonCore` is then a Swift package (`import BalloonCore`) with everything the
core offers: IRC, The Lounge, the comic engine and its drawing. Run the script again
after the core changes.
