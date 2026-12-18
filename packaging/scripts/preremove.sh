#!/bin/sh
set -eu

SERVICE_NAME="@@SERVICE_NAME@@"

# Stop and disable the unit only on pure package removal, never during upgrade.
# Debian passes "remove"; RPM passes "0".
if [ "${1:-}" = "remove" ] || [ "${1:-}" = "0" ]; then
  if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
    systemctl --no-reload disable --now "$SERVICE_NAME" >/dev/null 2>&1 || true
  fi
fi
