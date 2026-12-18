#!/bin/sh
# Build Sloppy Balloon as a Flatpak, in two steps, so that each architecture can be built on its own
# machine and the website gets one repository for all of them:
#
#   flatpak/build-release.sh build VERSION OUT
#       build for this machine's architecture: OUT/repo (unsigned) and the single-file bundle
#       OUT/SloppyBalloon-VERSION-ARCH.flatpak
#   flatpak/build-release.sh site VERSION OUT REPO...
#       merge the repositories of the build step into OUT/site/repo, sign it, and add a
#       .flatpakrepo, a .flatpakref and the install page
#
# Building needs flatpak-builder (FLATPAK_BUILDER; the Flatpak org.flatpak.Builder by default) and
# org.gnome.Sdk + Platform (see the manifest). Signing needs GPG_KEY_ID (fingerprint) in
# GNUPGHOME. Paths must be in your home: the builder Flatpak does not see the host's /tmp.
# GitHub Actions (.github/workflows/release.yml) runs the same steps.
set -eu

APP=io.github.sebastius.SloppyBalloon
STEP=$1
VERSION=$2
OUT=$(realpath -m "$3")
shift 3
SITE_URL=${SITE_URL:-https://sebastius.github.io/SloppyBalloon}
HERE=$(dirname "$(realpath "$0")")
TOP=$(dirname "$HERE")
WORK=${WORK:-$HOME/.cache/sloppy-balloon-flatpak}
FLATPAK_BUILDER=${FLATPAK_BUILDER:-flatpak run org.flatpak.Builder}

# ostree from the system, or else the one in the builder Flatpak
if ! command -v ostree >/dev/null; then
    ostree() { flatpak run --command=ostree org.flatpak.Builder "$@"; }
fi

build() {
    arch=$(flatpak --default-arch)
    rm -rf "$OUT"
    mkdir -p "$OUT" "$WORK"
    $FLATPAK_BUILDER --force-clean --disable-rofiles-fuse --state-dir="$WORK/state" \
        --default-branch=stable --repo="$OUT/repo" --subject="Sloppy Balloon $VERSION" \
        "$WORK/build" "$TOP/$APP.yml"
    flatpak build-update-repo "$OUT/repo"
    # the single-file bundle; the GNOME runtime comes from Flathub
    flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
        "$OUT/repo" "$OUT/SloppyBalloon-$VERSION-$arch.flatpak" "$APP" stable
    echo "built $VERSION for $arch in $OUT"
}

site() {
    : "${GPG_KEY_ID:?set GPG_KEY_ID to the signing key fingerprint}"
    gpg_home=${GNUPGHOME:-$HOME/.gnupg}
    # signing happens here with the system's flatpak, never in the builder's sandbox: gpg there
    # starts an agent of its own that outlives the build (and holds its output open)
    trap 'gpgconf --homedir "$gpg_home" --kill gpg-agent' EXIT
    repo=$OUT/site/repo
    rm -rf "$OUT/site"
    mkdir -p "$OUT/site"
    ostree init --mode=archive-z2 --repo="$repo"
    for src in "$@"; do
        for ref in $(flatpak repo --branches "$src" | cut -f1 | grep "^\(app\|runtime\)/.*/stable$"); do
            flatpak build-commit-from --src-repo="$src" --src-ref="$ref" --no-update-summary \
                --gpg-sign="$GPG_KEY_ID" --gpg-homedir="$gpg_home" "$repo" "$ref"
        done
    done
    flatpak build-update-repo --gpg-sign="$GPG_KEY_ID" --gpg-homedir="$gpg_home" \
        --title="Sloppy Balloon" --homepage="https://github.com/sebastius/SloppyBalloon" \
        --default-branch=stable --generate-static-deltas --prune "$repo"

    # how to add the repository: .flatpakrepo (the remote) and .flatpakref (the app)
    key=$(base64 -w0 "$HERE/sloppy-balloon.gpg")
    cat > "$OUT/site/sloppy-balloon.flatpakrepo" <<EOF
[Flatpak Repo]
Title=Sloppy Balloon
Url=$SITE_URL/repo/
Homepage=https://github.com/sebastius/SloppyBalloon
Comment=Sloppy Balloon, an IRC client that can show channels as a comic strip
Icon=$SITE_URL/icon.svg
GPGKey=$key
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
GPGKey=$key
EOF
    cp "$TOP/balloon/data/icons/hicolor/scalable/apps/$APP.svg" "$OUT/site/icon.svg"
    cp "$HERE/sloppy-balloon.gpg" "$OUT/site/"
    sed -e "s|@VERSION@|$VERSION|g" -e "s|@APP@|$APP|g" "$HERE/index.html" > "$OUT/site/index.html"
    touch "$OUT/site/.nojekyll"
    echo "site for $VERSION in $OUT/site:"
    flatpak repo --branches "$repo"
}

case "$STEP" in
    build) build ;;
    site) site "$@" ;;
    *) echo "usage: $0 build|site VERSION OUT [REPO...]" >&2; exit 2 ;;
esac
