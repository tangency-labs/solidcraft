#!/usr/bin/env bash
# Mac App Store signing material for .github/workflows/mas-build.yml (issue #26091):
#
#   packaging/macos/mas-signing.sh --setup     import the two store certificates into a temporary
#                                              keychain, write the App Store Connect API key, and
#                                              download the provisioning profiles; export what
#                                              packaging/macos/mas.sh reads through $GITHUB_ENV
#   packaging/macos/mas-signing.sh --cleanup   delete the keychain, the key and the profiles
#
# --setup reads from the environment:
#   MAS_APP_CERT_PEM         the Mac App Distribution certificate and its private key, PEM text
#   MAS_INSTALLER_CERT_PEM   the Mac Installer Distribution certificate and its private key, PEM text
#   MAS_API_KEY_ID, MAS_API_KEY_P8 (the AuthKey_<id>.p8 text), MAS_API_ISSUER, APPLE_TEAM_ID
# and needs RUNNER_TEMP and GITHUB_ENV. Nothing it writes is printed.
set -euo pipefail

KEYCHAIN="${RUNNER_TEMP:-}/mas.keychain-db"
KEYS="${RUNNER_TEMP:-}/mas-keys"
PROFILES="${RUNNER_TEMP:-}/mas-profiles"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# import <pem text> <keychain password>: as a .p12 with a throwaway password. /usr/bin/openssl
# (LibreSSL) writes the older .p12 encryption `security import` reads on every macOS.
import() {
  local pem="$RUNNER_TEMP/mas-cert.pem" p12="$RUNNER_TEMP/mas-cert.p12" pass
  pass="$(openssl rand -hex 24)"
  echo "::add-mask::$pass"
  (umask 077 && printf '%s\n' "$1" >"$pem")
  /usr/bin/openssl pkcs12 -export -in "$pem" -out "$p12" -passout "pass:$pass"
  security import "$p12" -P "$pass" -A -t cert -f pkcs12 -k "$KEYCHAIN"
  rm -f "$pem" "$p12"
}

setup() {
  : "${RUNNER_TEMP:?}" "${GITHUB_ENV:?}"
  : "${MAS_APP_CERT_PEM:?}" "${MAS_INSTALLER_CERT_PEM:?}" "${MAS_API_KEY_ID:?}" "${MAS_API_KEY_P8:?}" "${MAS_API_ISSUER:?}" "${APPLE_TEAM_ID:?}"
  local keychain_password app installer
  keychain_password="$(openssl rand -hex 24)"
  echo "::add-mask::$keychain_password"
  security create-keychain -p "$keychain_password" "$KEYCHAIN"
  security set-keychain-settings -lut 21600 "$KEYCHAIN"
  security unlock-keychain -p "$keychain_password" "$KEYCHAIN"
  import "$MAS_APP_CERT_PEM"
  import "$MAS_INSTALLER_CERT_PEM"
  security set-key-partition-list -S apple-tool:,apple:,codesign:,productbuild: -s -k "$keychain_password" "$KEYCHAIN" >/dev/null
  # shellcheck disable=SC2046 # the keychain paths have no spaces on the runner
  security list-keychains -d user -s "$KEYCHAIN" $(security list-keychains -d user | tr -d '"')
  app="$(security find-identity -v -p codesigning "$KEYCHAIN" | awk '/3rd Party Mac Developer Application|Apple Distribution/ { print $2; exit }')"
  installer="$(security find-identity -v "$KEYCHAIN" | awk '/3rd Party Mac Developer Installer|Mac Installer Distribution/ { print $2; exit }')"
  if [ -z "$app" ]; then echo "::error::MAS_APP_CERT_PEM holds no Mac App Distribution identity"; exit 1; fi
  if [ -z "$installer" ]; then echo "::error::MAS_INSTALLER_CERT_PEM holds no Mac Installer Distribution identity"; exit 1; fi
  mkdir -p "$KEYS" "$PROFILES"
  (umask 077 && printf '%s\n' "$MAS_API_KEY_P8" >"$KEYS/AuthKey_$MAS_API_KEY_ID.p8")
  python3 -I "$SCRIPT_DIR/mas_profiles.py" --key "$KEYS/AuthKey_$MAS_API_KEY_ID.p8" --key-id "$MAS_API_KEY_ID" \
    --issuer "$MAS_API_ISSUER" --out "$PROFILES" \
    io.tangencylabs.solidcraft io.tangencylabs.solidcraft.thumbnail io.tangencylabs.solidcraft.preview
  {
    echo "MAS_APP_IDENTITY=$app"
    echo "MAS_INSTALLER_IDENTITY=$installer"
    echo "MAS_PROFILES_DIR=$PROFILES"
    echo "MAS_API_KEYS_DIR=$KEYS"
  } >>"$GITHUB_ENV"
}

cleanup() {
  : "${RUNNER_TEMP:?}"
  security delete-keychain "$KEYCHAIN" || true
  rm -rf "$KEYS" "$PROFILES"
  rm -f "$RUNNER_TEMP/mas-cert.pem" "$RUNNER_TEMP/mas-cert.p12"
}

case "${1:-}" in
  --setup) setup ;;
  --cleanup) cleanup ;;
  *) echo "usage: $0 --setup | --cleanup" >&2; exit 2 ;;
esac
