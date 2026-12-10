#!/usr/bin/env bash
set -euo pipefail

# Verifies air-gap bundle hygiene across all built frontend SPAs:
# zero external CDN/font/analytics URLs and zero external script/stylesheet tags in built HTML.

BUNDLES=(
  "apps/studio/dist"
  "apps/web-portal/dist"
  "apps/edge-ui/dist"
  "apps/station/dist"
  "apps/hub-ui/dist"
)

for dir in "${BUNDLES[@]}"; do
  if [ ! -d "$dir" ]; then
    echo "ERROR: expected built frontend bundle directory missing: $dir" >&2
    exit 1
  fi
done

if grep -rnE '(fonts\.googleapis\.com|fonts\.gstatic\.com|cdn\.jsdelivr\.net|unpkg\.com|cdnjs\.cloudflare\.com|esm\.sh|googletagmanager\.com)' "${BUNDLES[@]}"; then
  echo "ERROR: external CDN/font URL detected in built frontend bundles" >&2
  exit 1
fi

if grep -rnE '<(script|link)[^>]+(src|href)=["'\'']https?://' "${BUNDLES[@]}" --include='*.html'; then
  echo "ERROR: external script or stylesheet tag detected in built HTML" >&2
  exit 1
fi

echo "OK: verified air-gap bundle hygiene across ${BUNDLES[*]} (zero external CDN/font/script links)."
