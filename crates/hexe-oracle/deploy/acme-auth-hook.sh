#!/bin/sh
# certbot --manual-auth-hook for hexe-oracle (DNS-01). Appends the challenge
# value to the file hexe-oracle serves as TXT _acme-challenge.<domain>
# ([dns] acme_txt_file). Both the apex and the wildcard challenge share that
# name, so values are appended, not replaced.
set -eu
file="${HEXE_ORACLE_ACME_FILE:-/var/lib/hexe-oracle/acme-txt}"
case "${CERTBOT_VALIDATION:-}" in
  ''|*[!A-Za-z0-9_-]*) echo "unexpected CERTBOT_VALIDATION" >&2; exit 1 ;;
esac
umask 022
printf '%s\n' "$CERTBOT_VALIDATION" >> "$file"
# The server is authoritative and the answer has TTL 0: no propagation wait.
sleep 2
