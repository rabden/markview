#!/bin/bash
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
for b in base final; do
  B=$BINS/markview-$b
  echo "===== $b"
  $D/idle.sh $B iw$b
  $D/idle.sh $B ib$b $DOCS/big.md
  echo -n "open big: "; $D/opencost.sh $B o$b
  for i in 1 2; do $D/bench2.sh $B s$b; done
  for i in 1 2; do $D/bench3.sh $B r$b; done
  for i in 1 2; do W=860 $D/sidetl.sh $B t$b | grep -v "^[0-9]"; done
  for i in 1 2; do $D/sidebench.sh $B sb$b; done
  for i in 1 2; do $D/libtl.sh $B l$b | grep -v "^[0-9]"; done
  $D/cycle.sh $B c$b 3
  $D/trimtest.sh $B tt$b $DOCS/images.md 0
done
