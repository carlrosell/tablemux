#!/bin/bash
# Measures the app: start, loading a 5,000-row page, scrolling it 600 frames, idle CPU and
# memory, `runs` times, and writes each run and their medians as JSON.
# Usage: bench/run-bench.sh <binary> <output dir> [runs]
# Needs the database from bench/setup.sh. TABLEMUX_BENCH_DRIVE=self makes the app draw its
# own frames, for when the screen is locked (macOS then stops a window's display frames).
set -u
bin=$1; out=$2; runs=${3:-5}
cfg=$(mktemp -d)
mkdir -p "$out"
for i in $(seq 1 "$runs"); do
  rm -rf "$cfg"; mkdir -p "$cfg"
  TABLEMUX_CONFIG_DIR="$cfg" TABLEMUX_THEME=dark \
  TABLEMUX_TEST_URL="postgres://$USER@localhost/${BENCH_DB:-tablemux_bench}" TABLEMUX_TEST_OPEN=orders_bench \
  TABLEMUX_BENCH="$out/run$i.json" timeout 120 "$bin" >/dev/null 2>&1
  sleep 1
done
rm -rf "$cfg"
python3 - "$out" <<'PY'
import json, glob, statistics, sys
out = sys.argv[1]
runs = [json.load(open(f)) for f in sorted(glob.glob(out + '/run*.json'))]
def get(d, k):
    for p in k.split('.'):
        d = d[p]
    return d
keys = ['first_frame_ms', 'table_ready_ms', 'scroll.cpu_ms_per_frame', 'scroll.fps', 'scroll.frame_interval_ms.p50',
        'scroll.frame_interval_ms.p95', 'scroll.frame_interval_ms.max', 'idle_cpu_percent', 'rss_mb_ready',
        'rss_mb_after_scroll', 'rss_mb_idle', 'peak_rss_mb']
med = {k: round(statistics.median(get(r, k) for r in runs), 2) for k in keys}
med['runs'] = len(runs)
med['toolkit'] = runs[0]['toolkit']
json.dump(med, open(out + '/median.json', 'w'), indent=2)
print(json.dumps(med, indent=2))
PY
