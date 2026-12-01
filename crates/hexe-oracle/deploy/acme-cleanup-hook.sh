#!/bin/sh
# certbot --manual-cleanup-hook for hexe-oracle (DNS-01): removes the
# challenge value the auth hook added.
set -eu
file="${HEXE_ORACLE_ACME_FILE:-/var/lib/hexe-oracle/acme-txt}"
[ -f "$file" ] || exit 0
case "${CERTBOT_VALIDATION:-}" in
  ''|*[!A-Za-z0-9_-]*) exit 0 ;;
esac
tmp="$file.tmp.$$"
grep -v -x -F -- "$CERTBOT_VALIDATION" "$file" > "$tmp" || true
mv "$tmp" "$file"
