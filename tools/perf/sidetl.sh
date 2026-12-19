#!/bin/bash
# sidetl.sh BIN TAG : one sidebar toggle on big.md, frame timeline
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
BIN=$1; TAG=$2
read PID WID < <($D/launch.sh $BIN $TAG sidebar $DOCS/big.md)
[ -n "$W" ] && xdotool windowsize $WID $W 760; sleep 10
eval $(xdotool getwindowgeometry --shell $WID)
xdotool mousemove $((X+WIDTH*2/3)) $((Y+HEIGHT/2)); xdotool click 1; sleep 1
TL=1 $D/drawtime.sh $BIN $PID 5 > /tmp/tl-$TAG &
( sleep 1; xdotool key ctrl+backslash ) &
S=$($D/sample.py $PID 5)
wait
echo "$TAG"; cat /tmp/tl-$TAG; echo "$S"
kill $PID
