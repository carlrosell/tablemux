#!/bin/bash
# Screenshots of every main view, light and dark, from the database bench/setup.sh makes.
# Usage: bench/shots.sh <binary> <output dir>  (a GPUI build needs `--features shots`)
set -u
here=$(cd "$(dirname "$0")" && pwd)
cfg=$(mktemp -d)
bin=$1; out=$2; mkdir -p "$out"
URL="postgres://$USER@localhost/${BENCH_DB:-tablemux_bench}"
Q="SELECT c.name, c.city, count(o.id) AS orders, sum(o.total) AS spent
FROM customers c
JOIN orders o ON o.customer_id = c.id
GROUP BY c.name, c.city
ORDER BY spent DESC;"
shot() { # name, env...
  local name=$1; shift
  for theme in light dark; do
    rm -rf "$cfg"; mkdir -p "$cfg"
    [ "$name" = 01-welcome ] && cp "$here/connections.json" "$cfg"/
    env TABLEMUX_CONFIG_DIR="$cfg" TABLEMUX_THEME=$theme "$@" timeout 60 "$bin" --screenshot "$out/$name-$theme.png" >/dev/null 2>&1
    [ -f "$out/$name-$theme.png" ] && echo "ok $name-$theme" || echo "MISSING $name-$theme"
  done
}
shot 01-welcome
shot 02-connection-form TABLEMUX_TEST_FORM=1
shot 03-table-data TABLEMUX_TEST_URL=$URL TABLEMUX_TEST_OPEN=customers
shot 04-structure TABLEMUX_TEST_URL=$URL TABLEMUX_TEST_OPEN=orders TABLEMUX_TEST_VIEW=structure
shot 05-query TABLEMUX_TEST_URL=$URL "TABLEMUX_TEST_SQL=$Q"
shot 06-explain TABLEMUX_TEST_URL=$URL "TABLEMUX_TEST_SQL=$Q" TABLEMUX_TEST_EXPLAIN=analyze
shot 07-autocomplete TABLEMUX_TEST_URL=$URL "TABLEMUX_TEST_COMPLETE=SELECT * FROM orders o JOIN cu|"
shot 08-activity TABLEMUX_TEST_URL=$URL TABLEMUX_TEST_ACTIVITY=all
shot 09-history TABLEMUX_TEST_URL=$URL TABLEMUX_TEST_HISTORY=1 "TABLEMUX_TEST_SQL=$Q"
shot 10-import TABLEMUX_TEST_URL=$URL TABLEMUX_TEST_OPEN=customers TABLEMUX_TEST_IMPORT=$here/import.csv
shot 11-big-table TABLEMUX_TEST_URL=$URL TABLEMUX_TEST_OPEN=orders_bench
rm -rf "$cfg"
