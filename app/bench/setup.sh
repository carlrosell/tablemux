#!/bin/bash
# Creates the database the benchmark and screenshots use: the shop tables from seed.sql
# plus orders_bench, 50,000 rows to scroll. Usage: bench/setup.sh [database]
set -eu
cd "$(dirname "$0")"
DB=${1:-tablemux_bench}
dropdb --if-exists "$DB"
createdb "$DB"
psql -q -d "$DB" -f seed.sql
psql -q -d "$DB" <<'SQL'
CREATE TABLE orders_bench (
  id bigserial PRIMARY KEY, customer text NOT NULL, email text, city text, status text,
  amount numeric(10,2), quantity int, created_at timestamptz, shipped boolean, note text);
INSERT INTO orders_bench (customer, email, city, status, amount, quantity, created_at, shipped, note)
SELECT 'Customer ' || g, 'user' || g || '@example.com',
  (ARRAY['Stockholm','Berlin','Lisbon','Austin','Osaka','Toronto'])[1 + g % 6],
  (ARRAY['new','paid','shipped','refunded'])[1 + g % 4],
  round((random() * 900 + 10)::numeric, 2), 1 + g % 9,
  now() - (g || ' minutes')::interval, g % 3 = 0,
  CASE WHEN g % 5 = 0 THEN NULL ELSE 'Leave at the door, ring twice #' || g END
FROM generate_series(1, 50000) g;
ANALYZE orders_bench;
SQL
echo "Created $DB"
