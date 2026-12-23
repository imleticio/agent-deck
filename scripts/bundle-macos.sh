#!/bin/bash
# Makes target/release/agent-deck.app, signed only for this Mac (ad hoc), and prints its path in the
# last line. It is put together in another folder and moved into place once it is whole: if anything
# fails, what was there stays as it was.
set -euo pipefail

app=target/release/agent-deck.app

fail() {
  echo "bundle-macos.sh: $1" >&2
  exit 1
}

[ "$(uname)" = Darwin ] || fail "it only works on macOS"
cd "$(dirname "${BASH_SOURCE[0]}")/.."
sources=crates/talo-app/macos

# --target-dir: the one of the environment or of the user's configuration would be another folder.
messages=$(cargo build --release --locked --package talo-app --bin agent-deck --target-dir target \
  --message-format=json-render-diagnostics)
# Cargo says where the program is: with a target chosen (CARGO_BUILD_TARGET, or build.target in the
# configuration) it is not target/release, and an old one may be there.
built=$(sed -n 's/^{"reason":"compiler-artifact",.*"executable":"\([^"]*\)".*/\1/p' <<<"$messages")
[ -n "$built" ] || fail "cargo does not say where the program is"
[ "$(wc -l <<<"$built")" -eq 1 ] || fail "several programs were built, choose one target: $built"
# …#talo-app@0.1.0, or …/talo-app#0.1.0
version=$(cargo pkgid --package talo-app)
version=${version##*[#@]}

# In the same volume, so moving it is one step.
mkdir -p target/release
stage=$(mktemp -d target/release/.agent-deck.XXXXXX)
clean() {
  # Cut between the two moves: the previous one goes back.
  if [ -e "$stage/previous.app" ] && [ ! -e "$app" ]; then
    mv "$stage/previous.app" "$app"
  fi
  rm -rf "$stage"
}
trap clean EXIT
trap 'exit 1' HUP INT TERM

new="$stage/agent-deck.app"
program="$new/Contents/MacOS/agent-deck"
plist="$new/Contents/Info.plist"
mkdir -p "$new/Contents/MacOS" "$new/Contents/Resources"
cp "$built" "$program"
cp "$sources/icon.icns" LICENSE THIRD_PARTY_NOTICES "$new/Contents/Resources/"
cp "$sources/Info.plist" "$plist"

# A library of Homebrew or of this repository would not be there on another day.
foreign=$(otool -L "$program" | tail -n +2 | awk '{print $1}' |
  grep -v -e '^/usr/lib/' -e '^/System/Library/' || true)
[ -z "$foreign" ] || fail "the program needs libraries that are not macOS's: $foreign"

system=$(otool -l "$program" | awk '$1 == "minos" { print $2; exit }')
[ -n "$system" ] || fail "the program does not say which macOS it needs"
plutil -insert CFBundleShortVersionString -string "$version" "$plist"
plutil -insert CFBundleVersion -string "$version" "$plist"
plutil -insert LSMinimumSystemVersion -string "$system" "$plist"
plutil -lint "$plist"

codesign --force --sign - "$new"
codesign --verify --strict --deep "$new"

if [ -e "$app" ]; then
  mv "$app" "$stage/previous.app"
fi
mv "$new" "$app"
echo "$app"
