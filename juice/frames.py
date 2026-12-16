#!/usr/bin/env python3
# juice-vodka: frame stats of a sweep from its mangohud log, over the route's measured window
# (citysweep: start + 8 s to start + 184.5 s, as xmem measures it; other routes: start to completed).
# usage: frames.py <results folder> <route>
import csv, glob, os, re, statistics as st, sys
from datetime import datetime, timezone

out, route = sys.argv[1], sys.argv[2]
ansi = re.compile(r'\x1b\[[0-9;]*m')
start = done = None
for line in open(os.path.join(out, 'run.log'), errors='replace'):
    line = ansi.sub('', line)
    m = re.match(r'^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z', line)
    if not m:
        continue
    t = datetime.fromisoformat(m.group(1)[:26]).replace(tzinfo=timezone.utc)
    if f'bench route: {route}: start' in line and start is None:
        start = t
    if f'bench route: {route}: completed' in line:
        done = t
csvs = [p for p in glob.glob(os.path.join(out, '*.csv')) if 'summary' not in p]
if start is None or not csvs:
    sys.exit('no route start or no mangohud log: nothing to measure')

# mangohud names the log after the local time it started logging
path = max(csvs, key=os.path.getmtime)
stamp = re.search(r'(\d{4}-\d\d-\d\d_\d\d-\d\d-\d\d)', os.path.basename(path)).group(1)
log0 = datetime.strptime(stamp, '%Y-%m-%d_%H-%M-%S').astimezone(timezone.utc)
s = (start - log0).total_seconds()
lo, hi = (s + 8, s + 184.5) if route == 'citysweep' else (s, (done - log0).total_seconds() if done else 1e9)

rows = list(csv.reader(open(path, errors='replace')))
h = next(i for i, r in enumerate(rows) if r and r[0] == 'fps')
fi, ei = rows[h].index('frametime'), rows[h].index('elapsed')
ft, t0 = [], None
for r in rows[h + 1:]:
    try:
        el, f = float(r[ei]), float(r[fi])
    except (ValueError, IndexError):
        continue
    t0 = el if t0 is None else t0
    if lo <= (el - t0) / 1e9 <= hi and f > 0:
        ft.append(f)
if len(ft) < 50:
    sys.exit(f'only {len(ft)} frames in the window')
ft.sort()
pct = lambda q: ft[min(len(ft) - 1, int(q * len(ft)))]
print(f'{route}: {len(ft)} frames over {hi - lo:.1f} s{"" if done else " (route did not complete)"}')
print(f'  avg {1000 * len(ft) / sum(ft):.1f} fps   1% low {1000 / pct(0.99):.1f}   0.1% low {1000 / pct(0.999):.1f}')
print(f'  frame time variation (stdev) {st.pstdev(ft):.2f} ms   longest frame {ft[-1]:.1f} ms   frames > 50 ms {sum(x > 50 for x in ft)}')
