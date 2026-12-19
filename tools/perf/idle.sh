#!/bin/bash
# idle.sh BIN TAG [FILE] : CPU and memory sitting idle 10 s after start
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
read PID WID < <($D/launch.sh $1 $2 sidebar $3)
sleep 12
echo "$2 idle $($D/sample.py $PID 8)"
kill $PID
