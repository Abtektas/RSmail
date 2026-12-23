#!/bin/sh
# Builds the signed Roligmail.app (release). Extra arguments go to `tauri build`.
set -e
cd "$(dirname "$0")/../apps/desktop"
APPLE_SIGNING_IDENTITY="$(sh ../../scripts/signing-identity.sh)"
export APPLE_SIGNING_IDENTITY
exec npm run tauri build -- --bundles app "$@"
