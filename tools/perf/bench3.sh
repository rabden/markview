#!/bin/bash
# bench3.sh BIN TAG : scroll over content already seen (down, up, then measure down again)
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
BIN=$1; TAG=$2
read PID WID < <($D/launch.sh $BIN $TAG sidebar $DOCS/big.md)
sleep 10
eval $(xdotool getwindowgeometry --shell $WID)
xdotool mousemove $((X+WIDTH*2/3)) $((Y+HEIGHT/2))
xdotool click --repeat 240 --delay 16 5; xdotool click --repeat 240 --delay 16 4; sleep 1
$D/drawtime.sh $BIN $PID 4 > /tmp/b3-$TAG &
( xdotool click --repeat 240 --delay 16 5 ) &
R=$($D/sample.py $PID 4)
wait
echo "$TAG $(cat /tmp/b3-$TAG) | $R"
kill $PID
