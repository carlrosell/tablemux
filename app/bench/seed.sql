CREATE TABLE customers (id serial PRIMARY KEY, name text NOT NULL, email text UNIQUE, city text, created_at timestamptz DEFAULT now());
CREATE TABLE products (id serial PRIMARY KEY, sku text UNIQUE NOT NULL, title text NOT NULL, price numeric(10,2) NOT NULL, stock int DEFAULT 0);
CREATE TABLE orders (id serial PRIMARY KEY, customer_id int NOT NULL REFERENCES customers(id), status text NOT NULL DEFAULT 'new', total numeric(10,2), placed_at timestamptz DEFAULT now());
CREATE TABLE order_items (order_id int REFERENCES orders(id) ON DELETE CASCADE, product_id int REFERENCES products(id), quantity int NOT NULL, PRIMARY KEY (order_id, product_id));
CREATE TABLE refunds (id serial PRIMARY KEY, order_id int REFERENCES orders(id), amount numeric(10,2), reason text);
CREATE INDEX orders_customer_idx ON orders(customer_id);
CREATE VIEW big_spenders AS SELECT c.name, sum(o.total) AS spent FROM customers c JOIN orders o ON o.customer_id = c.id GROUP BY c.name;
INSERT INTO customers (name, email, city, created_at) VALUES
 ('Ada Lovelace','ada@example.com','London','2026-01-04 09:12+00'),('Grace Hopper','grace@example.com','New York','2026-01-09 14:30+00'),
 ('Alan Turing','alan@example.com','Manchester','2026-02-11 08:05+00'),('Margaret Hamilton','margaret@example.com','Boston','2026-02-20 17:44+00'),
 ('Linus Torvalds',NULL,'Portland','2026-03-02 11:00+00'),('Barbara Liskov','barbara@example.com','Cambridge','2026-03-15 10:21+00'),
 ('Edsger Dijkstra','edsger@example.com','Austin','2026-04-01 13:37+00'),('Katherine Johnson','katherine@example.com','Hampton','2026-04-18 16:02+00'),
 ('Donald Knuth','don@example.com','Stanford','2026-05-05 09:59+00'),('Frances Allen','frances@example.com','Peru, NY','2026-05-27 12:12+00');
INSERT INTO products (sku,title,price,stock) VALUES ('KB-01','Mechanical keyboard',129.00,42),('MS-02','Wireless mouse',49.50,120),('MN-27','27" monitor',389.99,8),('DK-10','Standing desk',599.00,3),('LT-05','Desk lamp',34.90,77);
INSERT INTO orders (customer_id,status,total,placed_at) SELECT 1 + g % 10, (ARRAY['new','paid','shipped','refunded'])[1 + g % 4], round((20 + (g * 37) % 900)::numeric, 2), '2026-06-01'::timestamptz + (g || ' hours')::interval FROM generate_series(1, 60) g;
INSERT INTO order_items SELECT o.id, 1 + o.id % 5, 1 + o.id % 3 FROM orders o;
INSERT INTO refunds (order_id, amount, reason) SELECT id, total, 'Damaged in transit' FROM orders WHERE status = 'refunded' LIMIT 5;
