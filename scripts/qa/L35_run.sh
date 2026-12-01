#!/bin/sh
# usage: L35_run.sh script.py [args]  -- runs under a private mount ns with fake SecLists/dirb in /opt and /usr/share (tmpfs overlays)
d=$(dirname "$0"); s="$1"; shift
exec unshare -Urm sh -c '
mount -t tmpfs t /opt; mount -t tmpfs t /usr/share/dirb 2>/dev/null
mkdir -p /opt/SecLists/Discovery/Web-Content && printf "admin\nlogin\n" > /opt/SecLists/Discovery/Web-Content/common.txt
printf "a\nb\n" > /opt/SecLists/Discovery/Web-Content/raft-small-directories.txt
exec python3 -I "$0" "$@"' "$d/$s" "$@"
