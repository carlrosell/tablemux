#!/usr/bin/env bash
# Regenerates the README screenshots from a demo database.
#
#   docs/screenshots/capture.sh [shot...]
#
# Needs psql and a local PostgreSQL where the current user can create databases and
# roles. It (re)creates the database tablemux_demo and the login roles shop_admin,
# billing_worker, storefront and metabase, which connect without a password, so use a
# scratch server. DEMO_SERVER picks another one. Runs on macOS (it resizes with sips).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
server="${DEMO_SERVER:-postgres://$USER@localhost:5432}"
admin="$server/postgres"
db=tablemux_demo
# as_role <role>: a URL for the demo database as that role
as_role() { echo "postgres://$1@${server#*@}/$db?sslmode=disable"; }
url="$(as_role shop_admin)"
bin="$root/app/target/release/tablemux"
width="${SHOT_WIDTH:-1600}"

(cd "$root/app" && cargo build --release --quiet)
psql "$admin" -q -v ON_ERROR_STOP=1 <<SQL
SET client_min_messages = warning;
DROP DATABASE IF EXISTS $db WITH (FORCE);
DO \$\$ DECLARE r text; BEGIN
  FOREACH r IN ARRAY ARRAY['shop_admin', 'billing_worker', 'storefront', 'metabase'] LOOP
    IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = r) THEN EXECUTE format('CREATE ROLE %I LOGIN', r); END IF;
  END LOOP;
END \$\$;
CREATE DATABASE $db OWNER shop_admin;
-- Server activity shows other roles' queries, and can cancel them
GRANT pg_read_all_stats, pg_signal_backend TO shop_admin;
ALTER DATABASE $db SET timezone TO 'UTC';
SQL
psql "$url" -q -v ON_ERROR_STOP=1 -f "$here/seed.sql" >/dev/null
psql "$url" -q -c "GRANT ALL ON ALL TABLES IN SCHEMA public TO billing_worker, storefront, metabase"

cfg="$(mktemp -d)"
work="$(mktemp -d)"
trap 'rm -rf "$cfg" "$work"; jobs -p | xargs -r kill 2>/dev/null || true' EXIT

# Saved connections for the connection screen. None of them has a password.
cat >"$cfg/connections.json" <<'JSON'
[
  {"id":"a","name":"Shop (local)","color":[218,235,194],"tag":"Local","host":"localhost","port":5432,"user":"postgres","database":"shop","ssl_mode":"Disable","password_mode":"NoPassword"},
  {"id":"b","name":"Shop staging","color":[255,224,160],"tag":"Staging","host":"staging-db.internal","port":5432,"user":"app","database":"shop","ssl_mode":"Require","password_mode":"NoPassword","ssh":{"enabled":true,"host":"bastion.example.com","user":"deploy"}},
  {"id":"c","name":"Shop production","color":[255,190,190],"tag":"Production","host":"shop-prod.cluster-abc123.eu-north-1.rds.amazonaws.com","port":5432,"user":"readonly","database":"shop","ssl_mode":"VerifyFull","password_mode":"NoPassword"},
  {"id":"d","name":"Analytics warehouse","color":[200,215,255],"tag":"Development","host":"10.0.4.12","port":5433,"user":"analyst","database":"warehouse","ssl_mode":"Prefer","password_mode":"NoPassword"},
  {"id":"e","name":"Billing (testing)","color":[225,205,255],"tag":"Testing","host":"localhost","port":5434,"user":"billing","database":"billing_test","ssl_mode":"Disable","password_mode":"NoPassword"}
]
JSON

cat >"$work/new-products.csv" <<'CSV'
sku;name;price;stock;category_id
CF-RWA-250;Rwanda Huye, 250 g;17.50;120;1
CF-PER-250;Peru Cajamarca, 250 g;15.75;95;1
TE-GEN-100;Genmaicha, 100 g;10.50;60;2
BG-SRV-600;Glass server, 600 ml;27.00;40;3
MG-ESP-090;Espresso cup, 90 ml;12.00;150;4
GR-BRS-01;Grinder brush;8.00;300;5
CSV

# shot <name> <theme> [VAR=value...]: runs the app with those testing aids and saves the PNG.
shot() {
  local name="$1" theme="$2"; shift 2
  [ ${#only[@]} -eq 0 ] || [[ " ${only[*]} " == *" $name "* ]] || return 0
  echo "capturing $name ($theme)"
  env TABLEMUX_CONFIG_DIR="$cfg" TABLEMUX_THEME="$theme" TABLEMUX_TEST_SIZE=1280x800 "$@" \
    "$bin" --screenshot "$work/$name.png"
  sips --resampleWidth "$width" "$work/$name.png" --out "$here/$name.png" >/dev/null
}
only=("$@")
demo=(TABLEMUX_TEST_URL="$url")

shot connections dark
shot table-dark dark "${demo[@]}" TABLEMUX_TEST_OPEN=orders TABLEMUX_TEST_SELECT=3-3
shot table-light light "${demo[@]}" TABLEMUX_TEST_OPEN=orders TABLEMUX_TEST_SELECT=3-3
shot bulk-edit dark "${demo[@]}" TABLEMUX_TEST_OPEN=orders TABLEMUX_TEST_SELECT=1-6 TABLEMUX_TEST_BULK=status=shipped
shot structure dark "${demo[@]}" TABLEMUX_TEST_OPEN=orders TABLEMUX_TEST_VIEW=structure
shot sql-editor dark "${demo[@]}" TABLEMUX_TEST_SQL="SELECT c.first_name, c.last_name, c.country,
       count(o.order_id) AS orders,
       sum(o.total) AS lifetime_value
FROM customers c
JOIN order_totals o ON o.customer_id = c.id
WHERE o.status <> 'refunded'
GROUP BY c.id
ORDER BY lifetime_value DESC
LIMIT 50;"
shot autocomplete dark "${demo[@]}" TABLEMUX_TEST_COMPLETE="SELECT o.id, c.| FROM orders o JOIN customers c ON c.id = o.customer_id"
shot query-plan dark "${demo[@]}" TABLEMUX_TEST_EXPLAIN=analyze TABLEMUX_TEST_SQL="SELECT p.name, sum(i.quantity) AS sold
FROM order_items i
JOIN products p ON p.id = i.product_id
JOIN orders o ON o.id = i.order_id
WHERE o.placed_at >= '2025-06-01'
GROUP BY p.name
ORDER BY sold DESC;"
shot import-csv dark "${demo[@]}" TABLEMUX_TEST_OPEN=products TABLEMUX_TEST_IMPORT="$work/new-products.csv"

# Server activity: a session holding a lock, one waiting on it and a slow report.
if [ ${#only[@]} -eq 0 ] || [[ " ${only[*]} " == *" activity "* ]]; then
  PGAPPNAME=billing-worker psql "$(as_role billing_worker)" -q -c "BEGIN; LOCK TABLE orders IN ROW EXCLUSIVE MODE; UPDATE orders SET note = 'refund queued' WHERE id = 42; SELECT pg_sleep(60);" >/dev/null 2>&1 &
  sleep 1
  PGAPPNAME=storefront psql "$(as_role storefront)" -q -c "UPDATE orders SET status = 'shipped' WHERE id = 42;" >/dev/null 2>&1 &
  PGAPPNAME=metabase psql "$(as_role metabase)" -q -c "SELECT pg_sleep(60), count(*) FROM order_items i JOIN orders o ON o.id = i.order_id;" >/dev/null 2>&1 &
  sleep 2
  shot activity dark "${demo[@]}" TABLEMUX_TEST_ACTIVITY=select
  psql "$admin" -q -c "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '$db' AND pid <> pg_backend_pid()" >/dev/null
fi
