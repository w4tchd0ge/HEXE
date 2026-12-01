#!/bin/sh
# fake external editor: $1 = file. mode via QA_ED_MODE (append|fail|killself)
case "$QA_ED_MODE" in
  fail) printf 'X-Fail: 1\r\n' >> "$1"; exit 3;;
  kill) kill -9 $$;;
  *) python3 -I -c "
import sys
p=sys.argv[1]; d=open(p,'rb').read(); i=d.find(b'\n'); d=d[:i+1]+b'X-Ext: roundtrip\r\n'+d[i+1:]; open(p,'wb').write(d)" "$1";;
esac
