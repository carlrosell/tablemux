-- Demo "shop" database for the README screenshots. Deterministic: the same data every run.
SELECT setseed(0.42);

CREATE TABLE categories (
    id    serial PRIMARY KEY,
    name  text NOT NULL UNIQUE,
    slug  text NOT NULL UNIQUE
);

CREATE TABLE customers (
    id          serial PRIMARY KEY,
    email       text NOT NULL UNIQUE,
    first_name  text NOT NULL,
    last_name   text NOT NULL,
    country     char(2) NOT NULL DEFAULT 'US',
    city        text,
    vip         boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now()
);
COMMENT ON COLUMN customers.vip IS 'Gets free shipping on every order';

CREATE TABLE products (
    id           serial PRIMARY KEY,
    category_id  integer NOT NULL REFERENCES categories(id),
    sku          text NOT NULL UNIQUE,
    name         text NOT NULL,
    price        numeric(10,2) NOT NULL CHECK (price >= 0),
    stock        integer NOT NULL DEFAULT 0,
    active       boolean NOT NULL DEFAULT true
);

CREATE TYPE order_status AS ENUM ('pending', 'paid', 'shipped', 'delivered', 'refunded');

CREATE TABLE orders (
    id           serial PRIMARY KEY,
    customer_id  integer NOT NULL REFERENCES customers(id),
    status       order_status NOT NULL DEFAULT 'pending',
    placed_at    timestamptz NOT NULL DEFAULT now(),
    shipped_at   timestamptz,
    note         text
);
CREATE INDEX orders_customer_id_idx ON orders (customer_id);
CREATE INDEX orders_placed_at_idx ON orders (placed_at DESC);

CREATE TABLE order_items (
    id          serial PRIMARY KEY,
    order_id    integer NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    product_id  integer NOT NULL REFERENCES products(id),
    quantity    integer NOT NULL CHECK (quantity > 0),
    unit_price  numeric(10,2) NOT NULL
);
CREATE INDEX order_items_order_id_idx ON order_items (order_id);

CREATE TABLE reviews (
    id           serial PRIMARY KEY,
    product_id   integer NOT NULL REFERENCES products(id),
    customer_id  integer NOT NULL REFERENCES customers(id),
    rating       smallint NOT NULL CHECK (rating BETWEEN 1 AND 5),
    body         text,
    created_at   timestamptz NOT NULL DEFAULT now()
);

INSERT INTO categories (name, slug) VALUES
  ('Coffee', 'coffee'), ('Tea', 'tea'), ('Brewing gear', 'brewing-gear'),
  ('Mugs & cups', 'mugs-cups'), ('Grinders', 'grinders'), ('Gift cards', 'gift-cards');

INSERT INTO customers (email, first_name, last_name, country, city, vip, created_at)
SELECT lower(f || '.' || l || i) || '@example.com', f, l, split_part(c, ',', 1), split_part(c, ',', 2), random() < 0.12,
       timestamptz '2024-01-03 09:00+00' + (i * interval '17 hours 13 minutes')
FROM generate_series(1, 480) i,
LATERAL (SELECT (ARRAY['Ava','Liam','Noah','Emma','Olivia','Elijah','Mia','Lucas','Sofia','Mateo','Amara','Kai','Ingrid','Yuki','Priya','Omar','Lena','Hugo','Zara','Felix'])[1 + (i * 7) % 20] f,
                (ARRAY['Andersson','Garcia','Nakamura','Okafor','Silva','Novak','Müller','Rossi','Chen','Kowalski','Haddad','Fischer','Patel','Larsen','Dubois','Kim'])[1 + (i * 11) % 16] l,
                (ARRAY['US,Portland','US,Austin','SE,Stockholm','DE,Berlin','JP,Osaka','GB,Leeds','NL,Utrecht','CA,Toronto','BR,Curitiba','FR,Lyon'])[1 + (i * 3) % 10] c) x;

INSERT INTO products (category_id, sku, name, price, stock, active)
SELECT cat, sku, name, price, stock, active FROM (VALUES
  (1,'CF-ETH-250','Ethiopia Guji, 250 g',16.50,142,true),
  (1,'CF-COL-250','Colombia Huila, 250 g',14.00,210,true),
  (1,'CF-KEN-250','Kenya Nyeri AA, 250 g',18.75,64,true),
  (1,'CF-BRA-1K','Brazil Cerrado, 1 kg',38.00,35,true),
  (1,'CF-DEC-250','Swiss Water Decaf, 250 g',15.25,88,true),
  (1,'CF-ESP-500','House Espresso Blend, 500 g',22.00,301,true),
  (1,'CF-GUA-250','Guatemala Huehuetenango, 250 g',17.25,0,false),
  (2,'TE-SEN-100','Sencha Kabusecha, 100 g',12.00,77,true),
  (2,'TE-DJ-100','Darjeeling First Flush, 100 g',19.50,23,true),
  (2,'TE-OOL-100','Tieguanyin Oolong, 100 g',16.00,51,true),
  (2,'TE-ROO-200','Rooibos Vanilla, 200 g',9.75,140,true),
  (3,'BG-V60-02','Pour-over dripper, size 02',24.00,60,true),
  (3,'BG-KET-GN','Gooseneck kettle, 1 L',69.00,18,true),
  (3,'BG-SCL-01','Brew scale with timer',39.00,44,true),
  (3,'BG-FIL-100','Paper filters, 100 pack',6.50,520,true),
  (3,'BG-AER-01','Travel press',34.00,0,true),
  (4,'MG-STN-350','Stoneware mug, 350 ml',18.00,96,true),
  (4,'MG-GLS-200','Double-wall glass, 200 ml',14.50,130,true),
  (4,'MG-TRV-400','Insulated travel cup, 400 ml',29.00,57,true),
  (5,'GR-HND-01','Hand grinder, steel burrs',89.00,12,true),
  (5,'GR-ELC-01','Electric burr grinder',189.00,7,true),
  (6,'GC-025','Gift card, $25',25.00,9999,true),
  (6,'GC-050','Gift card, $50',50.00,9999,true),
  (6,'GC-100','Gift card, $100',100.00,9999,true)
) v(cat, sku, name, price, stock, active);

INSERT INTO orders (customer_id, status, placed_at, shipped_at, note)
SELECT 1 + floor(random() * 480)::int, s, p,
       CASE WHEN s IN ('shipped','delivered') THEN p + interval '1 day' * (1 + floor(random() * 3)) END,
       CASE WHEN random() < 0.06 THEN (ARRAY['Gift wrap, please','Leave at the back door','Birthday present','Call on arrival'])[1 + floor(random() * 4)::int] END
FROM (
  SELECT i, timestamptz '2025-01-02 08:00+00' + (i * interval '2 hours 37 minutes') p,
         (CASE WHEN i > 3280 THEN ARRAY['pending','paid','paid','shipped']
               ELSE ARRAY['delivered','delivered','delivered','delivered','shipped','refunded'] END)[1 + floor(random() * (CASE WHEN i > 3280 THEN 4 ELSE 6 END))::int]::order_status s
  FROM generate_series(1, 3320) i
) o;

INSERT INTO order_items (order_id, product_id, quantity, unit_price)
SELECT o.id, p.id, 1 + floor(random() * 3)::int, p.price
FROM orders o
CROSS JOIN LATERAL (SELECT id, price FROM products WHERE active AND o.id > 0 ORDER BY random() LIMIT 1 + floor(random() * 3)::int) p;

INSERT INTO reviews (product_id, customer_id, rating, body, created_at)
SELECT 1 + floor(random() * 21)::int, 1 + floor(random() * 480)::int, r,
       (ARRAY['Not for me.','Arrived late, tastes fine.','Good, would buy again.','Lovely, bright and sweet.','Best I have had this year!'])[r],
       timestamptz '2025-02-01 10:00+00' + (i * interval '9 hours 11 minutes')
FROM generate_series(1, 900) i, LATERAL (SELECT (CASE WHEN random() < 0.08 THEN 2 WHEN random() < 0.25 THEN 3 WHEN random() < 0.6 THEN 4 ELSE 5 END) + i * 0 r) x;

CREATE VIEW order_totals AS
SELECT o.id AS order_id, o.customer_id, o.status, o.placed_at,
       sum(i.quantity * i.unit_price) AS total, count(*) AS items
FROM orders o JOIN order_items i ON i.order_id = o.id
GROUP BY o.id;

CREATE FUNCTION customer_lifetime_value(cid integer) RETURNS numeric
LANGUAGE sql STABLE AS $$
  SELECT coalesce(sum(total), 0) FROM order_totals WHERE customer_id = cid AND status <> 'refunded'
$$;

CREATE FUNCTION touch_shipped() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.status = 'shipped' AND NEW.shipped_at IS NULL THEN NEW.shipped_at := now(); END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER orders_touch_shipped BEFORE UPDATE OF status ON orders
FOR EACH ROW EXECUTE FUNCTION touch_shipped();

ANALYZE categories, customers, products, orders, order_items, reviews;
