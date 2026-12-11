#!/bin/sh
# Prints the code-signing identity for local builds: $RSMAIL_SIGNING_IDENTITY,
# else the first valid "Apple Development" identity in the keychain.
# A stable signature keeps macOS Keychain "Always Allow" across rebuilds.
if [ -n "$RSMAIL_SIGNING_IDENTITY" ]; then
  echo "$RSMAIL_SIGNING_IDENTITY"
else
  security find-identity -v -p codesigning 2>/dev/null | awk '/"Apple Development/ {print $2; exit}'
fi
