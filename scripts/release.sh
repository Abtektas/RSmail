#!/bin/sh
# Builds and signs a release and uploads it to GitHub as a draft. Nobody gets it
# before the maintainer publishes the draft; then every installed release of
# Roligmail offers it.
#
# Usage, on a Mac, with the tag checked out:
#   sh scripts/release.sh v1.2.3 [more files, such as a Linux package]
#
# It runs on the maintainer's own Mac, because the private key must not be on
# GitHub: who takes over the account could otherwise send a program to every
# user. What is signed gets installed, so give it only files that you built
# yourself from the same commit.
#
# Once, before the first release:
#   ssh-keygen -t ed25519 -C roligmail-update -f ~/.ssh/roligmail_update
#   cp ~/.ssh/roligmail_update.pub scripts/update.pub    # and commit this file
# Keep a copy of the private key in a safe place. Without it, installed versions
# accept no more updates and need a new download by hand.
set -e
version=$1
key=${ROLIGMAIL_UPDATE_KEY_FILE:-$HOME/.ssh/roligmail_update}
repo=Abtektas/Roligmail
fail() { echo "$1" >&2; exit 1; }
echo "$version" | grep -Eqx 'v[0-9]+\.[0-9]+\.[0-9]+' || fail "Usage: $0 v1.2.3 [more files]"
shift
for file; do [ -f "$file" ] || fail "There is no file $file"; done
# Relative names of files still work after this.
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/files"
for file; do cp "$file" "$work/files/"; done
cd "$root"

[ "$(uname)" = Darwin ] || fail "The Mac app can only be built on a Mac"
[ -f scripts/update.pub ] || fail "scripts/update.pub is missing; the start of this file says how to make it"
public=$(cut -d ' ' -f 2 scripts/update.pub)
[ "$(ssh-keygen -y -f "$key" | cut -d ' ' -f 2)" = "$public" ] || fail "$key does not belong to scripts/update.pub"
[ -z "$(git status --porcelain)" ] || fail "There are changes that are not committed"
[ "$(git rev-parse HEAD)" = "$(git rev-parse "refs/tags/$version^{commit}")" ] || fail "$version is not checked out"
number=${version#v}
grep -qx "version = \"$number\"" Cargo.toml || fail "Cargo.toml has another version"
grep -q "\"version\": \"$number\"" apps/desktop/src-tauri/tauri.conf.json || fail "tauri.conf.json has another version"

# "-" signs without a certificate. An "Apple Development" one holds a private
# address, so it must not get into a release.
APPLE_SIGNING_IDENTITY=${ROLIGMAIL_RELEASE_IDENTITY:--}
export APPLE_SIGNING_IDENTITY
# This makes it a build that looks for updates, see crates/core/src/update.rs.
ROLIGMAIL_UPDATE_KEY=$public
export ROLIGMAIL_UPDATE_KEY
unset ROLIGMAIL_RELEASES
# No path of this Mac in the program.
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home"
export CARGO_ENCODED_RUSTFLAGS
(cd apps/desktop && npm ci && npm run tauri build -- --bundles app)
app=target/release/bundle/macos/Roligmail.app
codesign --verify --deep --strict "$app"
codesign -dvv "$app" > "$work/signature" 2>&1
if grep -q "Authority=Apple Development" "$work/signature"; then
  fail "The app is signed with a private certificate"
fi
[ "$("$app/Contents/MacOS/roligmail-desktop" --version)" = "$number" ] || fail "The app has another version"

case $(uname -m) in arm64) arch=arm64 ;; *) arch=x64 ;; esac
ditto -c -k --keepParent "$app" "$work/files/Roligmail-macos-$arch.zip"
{ echo "$version"; (cd "$work/files" && shasum -a 256 -- *); } > "$work/update.txt"
ssh-keygen -q -Y sign -f "$key" -n roligmail-update "$work/update.txt"
cat "$work/update.txt.sig" >> "$work/update.txt"
gh release create "$version" "$work"/files/* "$work/update.txt" --repo "$repo" \
  --verify-tag --draft --title "Roligmail $number" --generate-notes
echo "The draft is on GitHub. Look at it, then publish it there."
