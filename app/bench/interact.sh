#!/bin/bash
# Drives the real app with clicks and keys (TABLEMUX_TEST_INPUT) and checks what reached
# the database. Each scenario leaves a screenshot. Positions are window points in the
# default 1280×800 window.
# Usage: bench/interact.sh <binary built with --features shots> <output dir>
set -u
here=$(cd "$(dirname "$0")" && pwd)
bin=$1; out=$2; mkdir -p "$out"
db=tablemux_interact
dropdb --if-exists "$db" 2>/dev/null
createdb -T "${BENCH_DB:-tablemux_bench}" "$db"
url="postgres://$USER@localhost/$db"
cfg=$(mktemp -d)
fails=0
run() { # name, env...
  local name=$1; shift
  rm -rf "$cfg"; mkdir -p "$cfg"; cp "$here/connections.json" "$cfg"/
  env TABLEMUX_CONFIG_DIR="$cfg" "$@" timeout 90 "$bin" --screenshot "$out/$name.png" >/dev/null 2>&1
  [ -f "$out/$name.png" ] || { echo "FAIL $name: no screenshot"; fails=$((fails + 1)); }
}
check() { # name, sql, expected
  local got; got=$(psql -d "$db" -Atc "$2")
  if [ "$got" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: got '$got', wanted '$3'"; fails=$((fails + 1)); fi
}

# click a cell, ↓, double-click to edit, type, Return, ⌘S
run 01-edit-and-commit TABLEMUX_THEME=dark TABLEMUX_TEST_URL=$url TABLEMUX_TEST_OPEN=customers \
  "TABLEMUX_TEST_INPUT=click:646,188;key:down;dblclick:646,215;key:cmd-a;type:Paris;key:enter;key:cmd-s"
check "edit a cell and commit with ⌘S" "select city from customers where id = 4" "Paris"

# select two rows with ⇧↓, delete them, commit
run 02-delete-rows TABLEMUX_THEME=light TABLEMUX_TEST_URL=$url TABLEMUX_TEST_OPEN=refunds \
  "TABLEMUX_TEST_INPUT=click:646,188;key:shift-down;key:backspace;key:cmd-s"
check "delete two rows with ⇧↓ and Delete" "select count(*) from refunds" "3"

# ⌘T, type a statement, ⌘↩
run 03-query TABLEMUX_THEME=dark TABLEMUX_TEST_URL=$url "TABLEMUX_TEST_INPUT=key:cmd-t;type:update products set stock = 99 where sku = 'KB-01';key:cmd-enter"
check "type a query in a new tab and run it with ⌘↩" "select stock from products where sku = 'KB-01'" "99"

# ⌘F, type, Return
run 04-filter TABLEMUX_THEME=dark TABLEMUX_TEST_URL=$url TABLEMUX_TEST_OPEN=customers "TABLEMUX_TEST_INPUT=key:cmd-f;type:London;key:enter"

# sidebar click, right-click a cell
run 05-sidebar-and-menu TABLEMUX_THEME=light TABLEMUX_TEST_URL=$url "TABLEMUX_TEST_INPUT=click:61,229;rclick:520,215"

# ⌘N, type a name, Tab, a host
run 06-new-connection TABLEMUX_THEME=light "TABLEMUX_TEST_INPUT=key:cmd-n;type:My shop;key:tab;key:cmd-a;type:db.example.com"

# open a cell with line breaks and a tab, change nothing, Return, ⌘S: the text stays as it was
psql -q -d "$db" -c "update customers set city = E'one\\n\\ttwo' where id = 1"
psql -q -d "$db" -c "cluster customers using customers_pkey" # changed rows moved to the end; back in id order
run 07-multi-line-untouched TABLEMUX_THEME=dark TABLEMUX_TEST_URL=$url TABLEMUX_TEST_OPEN=customers \
  "TABLEMUX_TEST_INPUT=dblclick:646,134;key:enter;key:cmd-s"
check "opening a multi-line cell keeps its line breaks" "select city = E'one\\n\\ttwo' from customers where id = 1" "t"

# the details panel: the name field keeps the focus from one key to the next, and ⌘S works from it
run 08-details TABLEMUX_THEME=light TABLEMUX_TEST_URL=$url TABLEMUX_TEST_OPEN=customers \
  "TABLEMUX_TEST_INPUT=click:646,161;click:1130,225;key:cmd-a;type:A;type:n;type:n;key:cmd-s"
check "type in the details panel and commit with ⌘S" "select name from customers where id = 2" "Ann"

# Esc throws an edit in place away, so a later ⌘S has nothing to save
run 09-escape TABLEMUX_THEME=dark TABLEMUX_TEST_URL=$url TABLEMUX_TEST_OPEN=products \
  "TABLEMUX_TEST_INPUT=dblclick:470,134;type:QQ;key:escape;click:470,161;key:cmd-s"
check "Esc discards an edit in place" "select count(*) from products where products::text like '%QQ%'" "0"

rm -rf "$cfg"
dropdb "$db"
echo "$fails failed"
exit $((fails > 0))
