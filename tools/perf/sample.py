#!/usr/bin/env python3
"""Sample a process's CPU (all threads and main thread) and memory.
usage: sample.py PID SECONDS -> prints JSON with cpu% (of one core), main%, rss/pss MiB peak and end."""
import sys, os, time, json
pid = int(sys.argv[1]); secs = float(sys.argv[2])
hz = os.sysconf('SC_CLK_TCK')
def ticks(path):
    f = open(path).read(); rest = f[f.rindex(')')+2:].split()
    return int(rest[11]) + int(rest[12])
def mem():
    rss = pss = 0
    for l in open(f'/proc/{pid}/smaps_rollup'):
        if l.startswith('Rss:'): rss = int(l.split()[1])
        if l.startswith('Pss:'): pss = int(l.split()[1])
    return rss/1024, pss/1024
t0 = time.time(); a = ticks(f'/proc/{pid}/stat'); m = ticks(f'/proc/{pid}/task/{pid}/stat')
peak = (0,0)
while time.time() - t0 < secs:
    time.sleep(0.2); r = mem(); peak = (max(peak[0], r[0]), max(peak[1], r[1]))
dt = time.time() - t0
b = ticks(f'/proc/{pid}/stat'); n = ticks(f'/proc/{pid}/task/{pid}/stat')
end = mem()
print(json.dumps({"cpu": round((b-a)/hz/dt*100,1), "main": round((n-m)/hz/dt*100,1),
  "rss_peak": round(peak[0],1), "pss_peak": round(peak[1],1), "rss_end": round(end[0],1), "pss_end": round(end[1],1)}))
