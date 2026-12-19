#!/bin/bash
# trimtest.sh BIN TAG FILE [switch-to-index]
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
export DISPLAY=:99
read PID WID < <($D/launch.sh $1 $2 sidebar $3)
mem() { awk '/^Rss:/{r=$2}END{printf "%.1f", r/1024}' /proc/$PID/smaps_rollup; }
sleep 10; echo "open $(mem)"
if [ -n "$4" ]; then eval $(xdotool getwindowgeometry --shell $WID); xdotool mousemove $((X+100)) $((Y+164+33*$4)) click 1; sleep 5; echo "switched $(mem)"; fi
gdb -p $PID -batch -ex 'set language c' -ex 'call ((int(*)(unsigned long))malloc_trim)(0)' >/dev/null 2>&1; sleep 1; echo "trimmed $(mem)"
kill $PID
