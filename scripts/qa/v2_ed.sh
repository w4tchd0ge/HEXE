#!/bin/sh
# fake external editor for V2: $1 = file; QA_ED_MODE = append|fail|kill|huge|rm
case "$QA_ED_MODE" in
  fail) printf 'FAILED-EDIT\n' >> "$1"; exit 3;;
  kill) kill -9 $$;;
  rm) rm -f "$1";;
  huge) head -c 3000000 /dev/zero | tr '\0' 'A' >> "$1";;
  *) printf '\nEXT-ADDED line \033[31m end\n' >> "$1";;
esac
