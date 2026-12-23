#!/bin/sh
# Prints the code-signing identity for local builds: $ROLIGMAIL_SIGNING_IDENTITY,
# else the first "Apple Development" identity that is not revoked or
# expired (find-identity -v still lists those, marked CSSMERR_…).
# A stable signature keeps macOS Keychain "Always Allow" across rebuilds.
if [ -n "$ROLIGMAIL_SIGNING_IDENTITY" ]; then
  echo "$ROLIGMAIL_SIGNING_IDENTITY"
else
  security find-identity -v -p codesigning 2>/dev/null | awk '/"Apple Development/ && !/CSSMERR/ {print $2; exit}'
fi
