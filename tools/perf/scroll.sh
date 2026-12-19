#!/bin/bash
# scroll.sh PID WID SECONDS : wheel down at ~60 Hz while sampling
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
PID=$1; WID=$2; S=${3:-8}
eval $(xdotool getwindowgeometry --shell $WID)
xdotool mousemove $((X+WIDTH*2/3)) $((Y+HEIGHT/2))
N=$((S*60))
( xdotool click --repeat $N --delay 16 5 ) &
$D/sample.py $PID $S
wait
