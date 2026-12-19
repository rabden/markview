#!/bin/bash
# drawtime.sh BIN PID SECONDS -> per-frame Window::draw wall time stats (uprobe entry/return)
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
PERF=$(ls /usr/lib/linux-tools/*/perf | head -1)
BIN=$1; PID=$2; S=$3
A=$(nm $BIN | grep " T " | grep "6Window4draw$" | awk '{print $1}' | head -1)
OFF=$(printf '%x' $((0x$A - 0x1000)))
$PERF probe -q -d 'probe_*:*' >/dev/null 2>&1
$PERF probe -q -x $BIN -a "dr=0x$OFF" >/dev/null 2>&1
$PERF probe -q -x $BIN -a "drr=0x$OFF%return" >/dev/null 2>&1
EVS=$($PERF probe -l 2>/dev/null | awk '/dr/{print $1}' | paste -sd,)
$PERF record -q -e "$EVS" -p $PID -o /tmp/dt-$PID.data -- sleep $S >/dev/null 2>&1
$PERF script -i /tmp/dt-$PID.data -F time,event 2>/dev/null | python3 -c '
import sys,statistics
st=None; d=[]
for l in sys.stdin:
    p=l.split()
    if len(p)<2: continue
    t=float(p[0].rstrip(":")); ev=p[1]
    if "drr" in ev:
        if st is not None: d.append((t-st)*1000); st=None
    elif "dr" in ev: st=t
import os
if os.environ.get("TL"):
    print(" ".join("%.0f" % x for x in d))
d.sort()
if d: print("draws %d median %.1f ms p90 %.1f ms total %.0f ms" % (len(d), statistics.median(d), d[int(len(d)*0.9)], sum(d)))
'
