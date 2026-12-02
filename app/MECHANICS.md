# TableMux behaviour (PostgreSQL)

The rules the app follows. Machine-readable values are in `mechanics.json`.

## Connections
| Rule | Value |
|---|---|
| Saved per connection | name, status colour, tag, host/socket, port, user, password mode, database, SSL mode, limit rows, show system schemas, startup (bootstrap) commands |
| Default status colour | #F8F8F8 |
| Tags | local, development, testing, staging, production |
| Password modes | store (in a private file, not the keychain), ask every time, no password |
| SSL modes | disable / preferred / required (verify-ca and verify-full are not in this version) |
| Bootstrap commands | run right after connecting |
| Import from URL | a postgres:// address fills the form |
| Default port | 5432 |

## Browsing tables
| Rule | Value |
|---|---|
| Rows per page when a connection sets 0 | 1000 |
| Page query | `SELECT * FROM "schema"."table" [WHERE …] [ORDER BY …] LIMIT n OFFSET m` |
| Row count | planner estimate (`reltuples`) for unfiltered tables over 100,000 rows, exact `count(*)` otherwise |
| Item list | tables, views, materialized views, functions, sequences per schema; system schemas hidden unless asked |
| Filter operators | =, <>, <, >, <=, >=, IN, NOT IN, IS NULL, IS NOT NULL, BETWEEN, NOT BETWEEN, LIKE, ILIKE, Contains, Not contains, Has prefix, Has suffix, Raw SQL; "Any column" |
| Contains / prefix / suffix | case-insensitive (ILIKE) |
| Several filters | AND by default, OR optional |
| Editing | changes are held (yellow), new rows green, deleted rows red, then saved together with ⌘S in one transaction; Discard drops them |
| Rows are found by | primary key; without one, edits and deletes are refused |

## Structure
Columns (name, type, nullable, default, primary key, foreign key, comment), indexes,
constraints and triggers, read from pg_catalog / information_schema. Read-only in this
version.

## SQL editor
| Rule | Value |
|---|---|
| Run current statement (or selection) | ⌘↵ |
| Run all | ⌘⇧↵ |
| Show data / structure | ⌃⌘[ / ⌃⌘] |
| Several statements | one result tab each, stop at the first error |
| Statement splitting | `;` outside quotes, comments and $$ blocks |

## Look
| Value | Number |
|---|---|
| Data font size | 11 pt (drawn at 12.5 in egui, which renders smaller) |
| SQL font size | 11 pt (drawn at 12.5) |
| Sidebar font size | 13 pt |
| Row padding | 12 → row height 27 (11 + 12 + 4) |
| Alternating rows | on |
| Theme | opens in dark, with a light/dark switch |
