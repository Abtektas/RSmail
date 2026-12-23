#!/bin/sh
# Cargo runner on macOS: signs the app binaries with a stable identity before
# they run, so the Keychain "Always Allow" for the Google token survives
# rebuilds. Other binaries (tests) run unsigned as before.
bin="$1"
shift
case "$(basename "$bin")" in
  mailctl) ident=io.github.abtektas.mailctl ;;
  roligmail-desktop) ident=io.github.abtektas.roligmail ;;
  *) exec "$bin" "$@" ;;
esac
id="$(sh "$(dirname "$0")/signing-identity.sh")"
if [ -n "$id" ]; then
  codesign --force --sign "$id" --identifier "$ident" "$bin" 2>/dev/null ||
    echo "codesign-run: signing failed, running unsigned" >&2
else
  echo "codesign-run: no signing identity, running unsigned" >&2
fi
exec "$bin" "$@"
