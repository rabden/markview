#!/bin/bash
# drawcount.sh BIN PID SECONDS -> number of Window::draw calls in that time (uprobe)
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
PERF=$(ls /usr/lib/linux-tools/*/perf | head -1)
BIN=$1; PID=$2; S=$3
A=$(nm $BIN | grep " T " | grep "6Window4draw$" | awk '{print $1}' | head -1)
$PERF probe -q -d 'probe_*:*' >/dev/null 2>&1
$PERF probe -q -x $BIN -a "mvdraw=0x$(printf '%x' $((0x$A - 0x1000)))" >/dev/null 2>&1
EV=$($PERF probe -l 2>/dev/null | awk '/mvdraw/{print $1; exit}')
$PERF stat -e "$EV" -p $PID -x, -- sleep $S 2>&1 | grep mvdraw | cut -d, -f1
