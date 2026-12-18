#!/bin/sh
set -eu

SERVICE_NAME="@@SERVICE_NAME@@"

if [ ! -d /var/lib/zetik ]; then
  mkdir -p /var/lib/zetik
  chown zetik:zetik /var/lib/zetik
  chmod 0750 /var/lib/zetik
fi

if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || true

  # On Debian/Ubuntu upgrade, dpkg invokes postinst as: configure <old-version>
  if [ "${1:-}" = "configure" ] && [ -n "${2:-}" ]; then
    systemctl try-restart "$SERVICE_NAME" >/dev/null 2>&1 || true
  fi
fi
