#!/bin/sh
set -eu

SERVICE_NAME="@@SERVICE_NAME@@"

# Never remove /var/lib/zetik on package removal or purge so operator databases
# and cryptographic print ledgers remain intact.
if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || true

  # On RPM upgrade, postun of the old package runs with $1 >= 1.
  case "${1:-}" in
    ''|*[!0-9]*) ;;
    *)
      if [ "$1" -ge 1 ]; then
        systemctl try-restart "$SERVICE_NAME" >/dev/null 2>&1 || true
      fi
      ;;
  esac
fi
