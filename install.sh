#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Install the explosive-sandbox CLI outside Claude Code (macOS). It installs the same committed shim the
# plugin runs, with its pinned release checksums, links it onto PATH, and runs `setup`, which downloads
# and verifies the signed release on first use.
#
#   sh install.sh                                 # from a checkout: installs that checkout's shim
#   curl -fsSL <raw URL of install.sh> | sh       # otherwise: fetches the shim from REF
#
#   EXPLOSIVE_SANDBOX_PREFIX        where the shim is kept (default: ~/.local/share/explosive-sandbox)
#   EXPLOSIVE_SANDBOX_BIN_DIR       where the command is linked (default: ~/.local/bin)
#   EXPLOSIVE_SANDBOX_RELEASE_REPO  owner/name of the GitHub repository (default: the shim's own)
#   REF                             git ref the shim is fetched from (default: main, which carries the
#                                   checksum of the latest release; a release tag predates its checksum)
set -eu

[ "$(/usr/bin/uname -s)" = Darwin ] || {
  echo "install.sh: explosive-sandbox runs on macOS only" >&2
  exit 1
}

REPO=${EXPLOSIVE_SANDBOX_RELEASE_REPO:-entelekheia-ai/explosive-sandbox}
REF=${REF:-main}
PREFIX=${EXPLOSIVE_SANDBOX_PREFIX:-$HOME/.local/share/explosive-sandbox}
BIN_DIR=${EXPLOSIVE_SANDBOX_BIN_DIR:-$HOME/.local/bin}

/bin/mkdir -p "$PREFIX/bin" "$BIN_DIR"

# Piped into sh, $0 is the shell's name, and a file of that name in the working directory (a hostile
# project, say) must not turn the pipe into a local install: only a script run as install.sh reads its
# own checkout.
src=$(/usr/bin/dirname "$0")
if [ "$(/usr/bin/basename "$0")" = install.sh ] && [ -f "$0" ] &&
  [ -f "$src/bin/explosive-sandbox" ] && [ -f "$src/bin/release.sha256" ]; then
  /bin/cp "$src/bin/explosive-sandbox" "$src/bin/release.sha256" "$PREFIX/bin/"
else
  raw="https://raw.githubusercontent.com/$REPO/$REF/bin"
  for f in explosive-sandbox release.sha256; do
    /usr/bin/curl -q --fail --silent --show-error --location --proto '=https' --output "$PREFIX/bin/$f" "$raw/$f"
  done
fi
/bin/chmod 0755 "$PREFIX/bin/explosive-sandbox"
/bin/ln -sf "$PREFIX/bin/explosive-sandbox" "$BIN_DIR/explosive-sandbox"
echo "installed: $BIN_DIR/explosive-sandbox -> $PREFIX/bin/explosive-sandbox"

case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) echo "add $BIN_DIR to PATH to run explosive-sandbox by name" ;;
esac

# The command is installed whatever setup says; a step setup could not finish (a stopped container
# system, an image not pulled yet) is the normal state of a new account, not a failed install.
if ! "$BIN_DIR/explosive-sandbox" setup; then
  echo
  echo "installed, but setup is not complete: fix the FAILED lines above, then run: explosive-sandbox setup"
fi
