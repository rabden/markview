#!/bin/bash
# libtl.sh BIN TAG : topbar layout, toggle the library card twice, frame timeline
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
BIN=$1; TAG=$2
read PID WID < <($D/launch.sh $BIN $TAG topbar $DOCS/big.md)
[ -n "$W" ] && xdotool windowsize $WID $W 760; sleep 10
eval $(xdotool getwindowgeometry --shell $WID)
TL=1 $D/drawtime.sh $BIN $PID 5 > /tmp/lt-$TAG &
( sleep 1; xdotool mousemove $((X+WIDTH-50)) $((Y+18)) click 1; sleep 2; xdotool mousemove $((X+WIDTH-50)) $((Y+18)) click 1 ) &
S=$($D/sample.py $PID 5)
wait
echo "$TAG"; cat /tmp/lt-$TAG; echo "$S"
import -window $WID $OUT/lib-$TAG.png
kill $PID
