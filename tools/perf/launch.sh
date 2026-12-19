#!/bin/bash
# launch.sh BIN TAG LAYOUT [FILE]  -> prints PID and window id; app config in $D/home-TAG
D=$(cd "$(dirname "$0")" && pwd); DOCS=${DOCS:-$HOME/demo/docs}; BINS=${BINS:-$HOME/bins}; OUT=${OUT:-/tmp/markview-perf}; mkdir -p $OUT
BIN=$1; TAG=$2; LAYOUT=$3; FILE=$4
H=$OUT/home-$TAG; rm -rf $H; mkdir -p $H/.config/markview $H/.local/share
LIB=$(ls $DOCS/*.md | python3 -c 'import sys,json;print(json.dumps([l.strip() for l in sys.stdin]))')
cat > $H/.config/markview/settings.json <<J
{"layout_version":2,"dark":false,"layout":"$LAYOUT","sidebar_open":true,"library":$LIB}
J
export DISPLAY=:99 HOME=$H XDG_CONFIG_HOME=$H/.config XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=/tmp/xdg WAYLAND_DISPLAY= LP_NUM_THREADS=4
mkdir -p /tmp/xdg
setsid $BIN $FILE > $OUT/app-$TAG.log 2>&1 < /dev/null &
PID=$!
for i in $(seq 1 100); do WID=$(xdotool search --pid $PID 2>/dev/null | tail -1); [ -n "$WID" ] && break; sleep 0.2; done
echo "$PID $WID"
