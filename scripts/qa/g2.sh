#!/bin/sh
# G2 helper: g2.sh op args...  (wraps g1c.py; daemon dir = $G2DIR or <repo>/target/tmp/g2)
H=$(dirname "$0")
exec python3 -I "$H/g1c.py" "${G2DIR:-$H/../../target/tmp/g2}" "$@"
