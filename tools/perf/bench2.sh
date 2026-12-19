#!/bin/bash
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
BIN=$1; TAG=$2; LAYOUT=${3:-sidebar}
read PID WID < <($D/launch.sh $BIN $TAG $LAYOUT $DOCS/big.md)
sleep 10
$D/drawtime.sh $BIN $PID 7 > /tmp/dt-$TAG &
R=$($D/scroll.sh $PID $WID 7 | tail -1)
wait
echo "$TAG $(cat /tmp/dt-$TAG) | $R"
kill $PID
