#!/bin/bash
# opencost.sh BIN TAG [FILE] : main-thread and total CPU seconds spent in the first 12 s after launch with FILE
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
BIN=$1; TAG=$2; FILE=${3:-$DOCS/big.md}
read PID WID < <($D/launch.sh $BIN $TAG sidebar $FILE)
sleep 12
python3 - $PID <<'P'
import sys,os
pid=sys.argv[1]; hz=os.sysconf('SC_CLK_TCK')
def t(p):
    f=open(p).read(); r=f[f.rindex(')')+2:].split(); return (int(r[11])+int(r[12]))/hz
rss=[l for l in open(f'/proc/{pid}/smaps_rollup') if l.startswith('Rss:')][0].split()[1]
print("main %.2f s, all threads %.2f s, rss %.0f MB" % (t(f'/proc/{pid}/task/{pid}/stat'), t(f'/proc/{pid}/stat'), int(rss)/1024))
P
kill $PID
