#!/bin/bash
# sidebench.sh BIN TAG : toggle the sidebar 4 times on big.md while timing frames
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
BIN=$1; TAG=$2
read PID WID < <($D/launch.sh $BIN $TAG sidebar $DOCS/big.md)
[ -n "$W" ] && xdotool windowsize $WID $W 760; sleep 10
eval $(xdotool getwindowgeometry --shell $WID)
xdotool mousemove $((X+WIDTH*2/3)) $((Y+HEIGHT/2))
xdotool windowfocus --sync $WID 2>/dev/null; xdotool click 1; sleep 1
$D/drawtime.sh $BIN $PID 6 > /tmp/st-$TAG &
( for i in 1 2 3 4; do sleep 1.2; xdotool key ctrl+backslash; done ) &
S=$($D/sample.py $PID 6)
wait
echo "$TAG $(cat /tmp/st-$TAG) | $S"
import -window $WID $OUT/side-$TAG.png 2>/dev/null
kill $PID
