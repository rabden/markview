#!/bin/bash
# hoversweep.sh BIN TAG [LAYOUT] : open big.md, show library, sweep pointer over list 8s
D=$(cd "$(dirname "$0")" && pwd); export DOCS=${DOCS:-$HOME/demo/docs} OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
BIN=$1; TAG=$2; LAYOUT=${3:-topBar}
export MARKVIEW_FRAME_STATS=1
read PID WID < <(bash $D/launch.sh $BIN $TAG $LAYOUT $DOCS/big.md)
xdotool windowsize $WID 1500 900; xdotool windowmove $WID 0 0; sleep 6
eval $(xdotool getwindowgeometry --shell $WID)
if [ "$LAYOUT" = topBar ]; then
  # the library button sits left of settings in the header
  xdotool mousemove $((X+WIDTH-50)) $((Y+18)) click 1; sleep 2
  LX=$((X+WIDTH-140)); TOP=$((Y+120)); BOT=$((Y+HEIGHT-60))
else
  LX=$((X+100)); TOP=$((Y+200)); BOT=$((Y+HEIGHT-60))
fi
import -window $WID $OUT/before-$TAG.png
xdotool mousemove $LX $TOP; sleep 1
S0=$(grep -c frames $OUT/app-$TAG.log)
( for r in 1 2 3 4 5 6 7 8; do for y in $(seq $TOP 12 $BOT); do xdotool mousemove $LX $y; done; for y in $(seq $BOT -12 $TOP); do xdotool mousemove $LX $y; done; done ) &
bash $D/drawtime.sh $BIN $PID 8 > $OUT/dt-$TAG &
S=$(python3 $D/sample.py $PID 8)
wait
echo "$TAG $S"; cat $OUT/dt-$TAG; tail -n +$((S0+1)) $OUT/app-$TAG.log | grep frames | tr '\n' ' '; echo
import -window $WID $OUT/hover-$TAG.png
kill $PID
