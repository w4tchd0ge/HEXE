#!/bin/sh
# PostToolUse(Edit|Write): rustfmt the edited .rs file. No cargo build, so it
# costs nothing on the shared box. Never fails the tool call.
f=$(python3 -I -c 'import json,sys; d=json.load(sys.stdin); print(d.get("tool_input",{}).get("file_path") or d.get("tool_response",{}).get("filePath") or "")' 2>/dev/null) || exit 0
case "$f" in *.rs) ;; *) exit 0 ;; esac
[ -f "$f" ] || exit 0
command -v rustfmt >/dev/null 2>&1 || exit 0
rustfmt --edition 2021 "$f" >/dev/null 2>&1 || true
exit 0
