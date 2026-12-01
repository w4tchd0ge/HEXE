#!/bin/bash
# usage: qc_start.sh ROWS COLS  -> tmux session qa with scratch dirs under $QC (default /tmp/qcq)
QC=${QC:-/tmp/qcq}; R=${1:-24}; C=${2:-80}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p $QC/cfg $QC/data $QC/log $QC/home $QC/xdg
# Every XDG dir too: --config-dir alone leaves state/cache in the real ones.
tmux kill-session -t qa 2>/dev/null
tmux new-session -d -s qa -x $C -y $R "env HOME=$QC/home XDG_CONFIG_HOME=$QC/xdg/config XDG_DATA_HOME=$QC/xdg/data XDG_STATE_HOME=$QC/xdg/state XDG_CACHE_HOME=$QC/xdg/cache HEXE_KEYCHAIN=memory $ROOT/target/debug/hexe --data-dir $QC/data --config-dir $QC/cfg --log-dir $QC/log --project $QC/proj ${EXTRA}"
