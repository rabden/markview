#!/bin/bash
# cycle.sh BIN TAG ROUNDS : open library files one after another (sidebar layout) and log memory
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
BIN=$1; TAG=$2; R=${3:-3}
read PID WID < <($D/launch.sh $BIN $TAG sidebar)
sleep 6
eval $(xdotool getwindowgeometry --shell $WID)
mem() { awk '/^Rss:/{r=$2}/^Pss:/{p=$2}END{printf "%.1f %.1f", r/1024, p/1024}' /proc/$PID/smaps_rollup; }
echo "start $(mem)"
for round in $(seq 1 $R); do
  for i in 0 2 3 4 5 6 7 8 9 10 11; do
    xdotool mousemove $((X+100)) $((Y+164+33*i)) click 1; sleep 2.5
  done
  echo "round$round $(mem)"
done
xdotool mousemove $((X+100)) $((Y+164+33*1)) click 1; sleep 6; echo "big $(mem)"
xdotool mousemove $((X+100)) $((Y+164+33*0)) click 1; sleep 4; echo "after-big $(mem)"
kill $PID
