#!/bin/sh
set -eu

# Create the dedicated zetik system group and user when absent.
if ! getent group zetik >/dev/null 2>&1; then
  if command -v groupadd >/dev/null 2>&1; then
    groupadd --system zetik
  elif command -v addgroup >/dev/null 2>&1; then
    addgroup --system zetik
  else
    echo "ERROR: neither groupadd nor addgroup is available to create group 'zetik'" >&2
    exit 1
  fi
fi

if ! getent passwd zetik >/dev/null 2>&1; then
  nologin_shell="/usr/sbin/nologin"
  if [ ! -x "$nologin_shell" ]; then
    nologin_shell="/sbin/nologin"
  fi
  if [ ! -x "$nologin_shell" ]; then
    nologin_shell="/bin/false"
  fi

  if command -v useradd >/dev/null 2>&1; then
    useradd \
      --system \
      --gid zetik \
      --home-dir /var/lib/zetik \
      --no-create-home \
      --shell "$nologin_shell" \
      --comment "Zetik system service" \
      zetik
  elif command -v adduser >/dev/null 2>&1; then
    adduser \
      --system \
      --ingroup zetik \
      --home /var/lib/zetik \
      --no-create-home \
      --shell "$nologin_shell" \
      zetik
  else
    echo "ERROR: neither useradd nor adduser is available to create user 'zetik'" >&2
    exit 1
  fi
fi

# Ensure configuration and persistent state directories exist with least-privilege ownership.
if [ ! -d /etc/zetik ]; then
  mkdir -p /etc/zetik
  chown root:zetik /etc/zetik
  chmod 0750 /etc/zetik
fi

if [ ! -d /var/lib/zetik ]; then
  mkdir -p /var/lib/zetik
  chown zetik:zetik /var/lib/zetik
  chmod 0750 /var/lib/zetik
fi
