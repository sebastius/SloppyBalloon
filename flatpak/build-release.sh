#!/bin/sh
# Build Sloppy Balloon as a Flatpak: a signed repository for the website (with a .flatpakref and
# a small install page) and a single-file bundle for the release page.
#
#   flatpak/build-release.sh VERSION OUT
#
# Needs org.flatpak.Builder and org.gnome.Sdk + Platform (see the manifest) installed, and a GPG
# key: GPG_KEY_ID (fingerprint) in GNUPGHOME. Paths must be in your home (the builder is a
# Flatpak and does not see the host's /tmp). The same script runs in GitHub Actions.
set -eu

APP=io.github.sebastius.SloppyBalloon
VERSION=$1
OUT=$(realpath -m "$2")
SITE_URL=${SITE_URL:-https://sebastius.github.io/SloppyBalloon}
ARCH=$(flatpak --default-arch)
HERE=$(dirname "$(realpath "$0")")
TOP=$(dirname "$HERE")
WORK=${WORK:-$HOME/.cache/sloppy-balloon-flatpak}
: "${GPG_KEY_ID:?set GPG_KEY_ID to the signing key fingerprint}"
GPG_HOME=${GNUPGHOME:-$HOME/.gnupg}
# the Flatpak of flatpak-builder by default; CI uses the distribution's
FLATPAK_BUILDER=${FLATPAK_BUILDER:-flatpak run org.flatpak.Builder}

# Signing happens out here with the system's flatpak: gpg in the builder's sandbox starts an agent
# of its own that outlives the build (and holds its output open)
trap 'gpgconf --homedir "$GPG_HOME" --kill gpg-agent' EXIT

rm -rf "$OUT"
mkdir -p "$OUT/site" "$WORK"
REPO=$OUT/site/repo

# 1. build and commit into a fresh repository (users only need the newest build), then sign it
$FLATPAK_BUILDER --force-clean --disable-rofiles-fuse --state-dir="$WORK/state" \
    --default-branch=stable --repo="$REPO" --subject="Sloppy Balloon $VERSION" "$WORK/build" "$TOP/$APP.yml"
for ref in $(flatpak repo --branches "$REPO" | cut -f1 | grep "^\(app\|runtime\)/.*/$ARCH/stable$"); do
    kind=$(echo "$ref" | cut -d/ -f1)
    flatpak build-sign --gpg-sign="$GPG_KEY_ID" --gpg-homedir="$GPG_HOME" $([ "$kind" = runtime ] && echo --runtime) \
        "$REPO" "$(echo "$ref" | cut -d/ -f2)" stable
done
flatpak build-update-repo --gpg-sign="$GPG_KEY_ID" --gpg-homedir="$GPG_HOME" \
    --title="Sloppy Balloon" --homepage="https://github.com/sebastius/SloppyBalloon" \
    --default-branch=stable --generate-static-deltas --prune "$REPO"

# 2. the single-file bundle; the GNOME runtime comes from Flathub
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
    "$REPO" "$OUT/SloppyBalloon-$VERSION-$ARCH.flatpak" "$APP" stable

# 3. how to add the repository: .flatpakrepo (the remote) and .flatpakref (the app)
KEY=$(base64 -w0 "$HERE/sloppy-balloon.gpg")
cat > "$OUT/site/sloppy-balloon.flatpakrepo" <<EOF
[Flatpak Repo]
Title=Sloppy Balloon
Url=$SITE_URL/repo/
Homepage=https://github.com/sebastius/SloppyBalloon
Comment=Sloppy Balloon, an IRC client that can show channels as a comic strip
Icon=$SITE_URL/icon.svg
GPGKey=$KEY
EOF
cat > "$OUT/site/$APP.flatpakref" <<EOF
[Flatpak Ref]
Name=$APP
Branch=stable
Title=Sloppy Balloon
Url=$SITE_URL/repo/
SuggestRemoteName=sloppy-balloon
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
IsRuntime=false
GPGKey=$KEY
EOF
cp "$TOP/balloon/data/icons/hicolor/scalable/apps/$APP.svg" "$OUT/site/icon.svg"
cp "$HERE/sloppy-balloon.gpg" "$OUT/site/"
sed -e "s|@VERSION@|$VERSION|g" -e "s|@APP@|$APP|g" "$HERE/index.html" > "$OUT/site/index.html"
touch "$OUT/site/.nojekyll"
echo "built $VERSION for $ARCH in $OUT"
