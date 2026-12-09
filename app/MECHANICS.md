# TableMux behavior (PostgreSQL)

The rules the app follows. Machine-readable values are in `mechanics.json`.

## Connections
| Rule | Value |
|---|---|
| Saved per connection | name, status color, tag, host/socket, port, user, password mode, database, SSL mode, limit rows, show system schemas, startup (bootstrap) commands, SSH tunnel |
| Default status color | #F8F8F8 |
| Tags | local, development, testing, staging, production |
| Password modes | save in Keychain, ask every time, no password |
| Saved passwords | macOS Keychain, service "TableMux", account = connection id (SSH: id + ":ssh"); connections.json holds none |
| Saved passwords on Linux | desktop keyring through the Secret Service, same service and accounts; without a keyring they stay in connections.json (mode 0600) and the mode reads "Store password" |
| Passwords from older versions | moved from connections.json to the Keychain on first start; one that can't be moved stays in the file |
| SSL modes | disable / preferred / required / verify-ca / verify-full |
| Preferred, required | encrypt without checking the certificate (as libpq does) |
| Verify CA | the certificate must be signed by a trusted CA; the host name isn't checked |
| Verify full | as verify CA, and the certificate must list the host name |
| Root certificate | PEM (one or a bundle) or DER file; when set, only it is trusted; empty = the Mac's trusted certificates |
| Verify full over SSH | checks the database host name, not 127.0.0.1 |
| Bootstrap commands | run right after connecting |
| Import from URL | a postgres:// address fills the form, including sslmode and sslrootcert |
| Default port | 5432 |
| SSH tunnel | runs the Mac's `ssh`, so ~/.ssh/config, the SSH agent, keys and known_hosts apply |
| SSH host, port, user | empty port or user = ssh's default or ~/.ssh/config |
| SSH key | empty = SSH agent and default keys; the menu lists ~/.ssh keys that have a .pub file |
| SSH password | used for a password login or a key passphrase; saved in the Keychain |
| Database host with SSH | as seen from the SSH server; a /path is a Unix socket there |
| Unknown SSH server | trusted the first time; a changed key is refused |
| SSH tunnel lifetime | one per open connection; closes on disconnect, quit or crash |

## Browsing tables
| Rule | Value |
|---|---|
| Rows per page when a connection sets 0 | 100 |
| Page query | `SELECT * FROM "schema"."table" [WHERE …] [ORDER BY …] LIMIT n OFFSET m` |
| Row count | planner estimate (`reltuples`) for unfiltered tables over 100,000 rows, exact `count(*)` otherwise |
| Item list | tables, views, materialized views, functions, sequences per schema; system schemas hidden unless asked |
| Filter operators | =, <>, <, >, <=, >=, IN, NOT IN, IS NULL, IS NOT NULL, BETWEEN, NOT BETWEEN, LIKE, ILIKE, Contains, Not contains, Has prefix, Has suffix, Raw SQL; "Any column" |
| Contains / prefix / suffix | case-insensitive (ILIKE) |
| Several filters | AND by default, OR optional |
| Editing | changes are held (yellow), new rows green, deleted rows red, then saved together with ⌘S in one transaction; Discard drops them |
| Rows are found by | primary key; without one, edits and deletes are refused |
| Selecting rows | click = one row, ⌘-click = add or remove a row, ⇧-click / ⇧↑↓ = range from the last clicked row, ⌘A = every row on the page, Esc = back to the focused row |
| Bulk editing | with several rows selected, an edit started in one of them (Enter, or right-click → Edit cell) is written to that column in every selected row; leaving the value unchanged is not an edit |
| Bulk actions | the right-click menu, ⌫ and the − Row button act on the whole selection: Set NULL, Set empty, Duplicate (copies are selected), Delete (restores when every selected row is already marked) |
| Row details with several rows | each field shows the shared value or "Multiple values"; typing writes to every selected row that isn't marked for deletion |
| Foreign-key links | cells of a foreign-key column end in →; clicking it (or right-click → Open the row in …, or → next to the field in Row details) opens the referenced table filtered with one `=` filter per key column, and selects the first row |
| Which tab a link opens in | a tab already showing that table, if it has no unsaved changes and isn't the tab the link was followed from; otherwise a new tab |
| Referenced by | Row details lists every foreign key in other tables that points at this table; clicking one opens that table filtered to the rows that point at the selected row. Shown for one saved row; keys with a NULL part link to nothing |
| Filter bar actions | Match, Clear and Apply move to a line of their own when the bar is too narrow |
| Copy | ⌘C copies the focused cell, or every selected row as tab-separated lines |
| Pending changes | shown in their own bar above the bottom bar, with Review, Discard and Commit |

## Export
| Rule | Value |
|---|---|
| Table tab | every row matching the applied filters, in the current sort: `COPY (SELECT * …) TO STDOUT WITH (FORMAT csv, HEADER)`, streamed to the file |
| Query tab | the shown result, from memory |
| Unsaved edits | not included; the export reads the database |
| File | `~/Downloads/<table>-<unix time>.csv` (`/`, `:` and `\` become `_`), never over an existing file |
| Progress | rows and MB every 150 ms; Stop cancels the query |
| Stopped, failed, or window closed mid-export | the partial file is deleted |
| Done | toast with the row count and Show in Finder, for 8 s |

## Import
| Rule | Value |
|---|---|
| Start | a table tab's import button (file picker, opens in Downloads) or a file dropped on the window while a table tab is open |
| Separator | comma, semicolon, tab or pipe: the one that splits the first 20 records into the same number of values (more than one) |
| Header | on when a value in the first row names a table column, or the first row has no numbers where the second has some; can be switched |
| Column matching | by name, ignoring case, spaces and punctuation ("Customer ID" = customer_id); without a header, by position; each table column once |
| Never offered | generated columns |
| Required | NOT NULL columns without a default (identity columns aside) must get a file column |
| Values | empty and unquoted = NULL, `""` = empty text; missing trailing values = NULL; extra values ignored; a UTF-8 BOM is skipped |
| Encoding | UTF-8 only; other files are refused before importing |
| Preview | the first 5 data rows, from the first 256 KB of the file |
| Method | `COPY "schema"."table" (columns) FROM STDIN WITH (FORMAT csv)`, the file re-written on the fly with only the chosen columns |
| Atomic | one statement: a failure or Stop keeps none of the rows |
| Progress | rows and percent of the file every 150 ms; Stop aborts the COPY |
| Error | the server's message plus the data row and column it was about; the form reopens with it |
| Done | toast with the row count; the table reloads |

## Structure
Columns (name, type, nullable, default, primary key, foreign key, comment), indexes,
constraints and triggers, read from pg_catalog / information_schema.

| Rule | Value |
|---|---|
| Column editing | tables only: Add column, double-click (or right-click → Edit column…) to change, right-click → Drop column… |
| Editable fields | name, type, default (an SQL expression), NOT NULL, comment |
| Generated SQL | shown live in the dialog; order: RENAME, DROP DEFAULT (if the type and default both change), TYPE … USING col::type, SET/DROP DEFAULT, SET/DROP NOT NULL, COMMENT |
| Transaction | all statements of one change run in one transaction; on error nothing changes and the dialog shows the error |
| Pending data edits | must be committed or discarded first |
| Index editing | tables only: Add index; right-click → Drop index… |
| Index options | columns in the order picked, name (empty: `<table>_<cols>_idx`, or `_key` when unique), method btree/hash/gin/gist/brin, unique, partial WHERE, CONCURRENTLY |
| Single statements | run without BEGIN/COMMIT (still atomic), so CREATE INDEX CONCURRENTLY works |
| Indexes behind a constraint | dropping one drops its PRIMARY KEY / UNIQUE constraint (ALTER TABLE … DROP CONSTRAINT), after a warning |
| Constraints | read-only; change them with a SQL query |

## SQL editor
| Rule | Value |
|---|---|
| Run current statement (or selection) | ⌘↵ |
| Run all | ⌘⇧↵ |
| Show data / structure | ⌃⌘[ / ⌃⌘] |
| Several statements | one result tab each, stop at the first error |
| Statement splitting | `;` outside quotes, comments and $$ blocks |
| Autocomplete opens | typing a name character or `.`; ⌃Space anywhere; never inside strings, comments or quoted names |
| Autocomplete keys | ↑↓ choose, Tab or ↵ insert, Esc close (the editor keeps focus); clicking a row inserts it |
| After `x.` | columns of table or alias `x`, else the relations and functions of schema `x` |
| After FROM, JOIN, UPDATE, INTO, TABLE, TRUNCATE (or `,` in a FROM list) | relations: current schema first, then schemas, then `schema.table` |
| Elsewhere | columns of the statement's tables, then relations, functions, keywords |
| Matching | case-insensitive prefix; at most 60 suggestions |
| Inserted text | names quoted when needed (`"Mixed Case"`); keywords and built-in functions in the case you typed; functions as `name()` with the cursor inside |
| Catalog | schemas, relations (5,000), columns (60,000) and functions outside pg_catalog / information_schema, loaded with the item list |

## Query history
| Rule | Value |
|---|---|
| Recorded | statements run in the SQL editor (also explained ones), structure changes (columns, indexes, drops) and sequence opens; not saved row edits (those are in the console) |
| Kept | per saved connection, across restarts: `history/<connection id>.jsonl` in the settings folder, readable by you only (0600) |
| Repeats | a statement run again moves to the top; each statement is listed once |
| Size | newest 1,000 per connection; statements over 64 KB stay for the session only |
| Panel | newest first under Today, Yesterday and dates; time on the right, plus the database when it isn't the current one |
| Search | every word must appear, any case |
| Open | double-click, or right-click: Open in new query, Copy SQL, Remove from history |
| Clear… | asks first; forgets the whole connection's history. Removing a connection deletes its history |

## Server activity
| Rule | Value |
|---|---|
| Open | the pulse icon in the toolbar; one tab per window |
| Connection | its own, opened with the tab and closed with it, so it works while another tab's query hangs |
| Lists | client sessions and autovacuum workers from `pg_stat_activity`, on every database of the server, without its own |
| Refresh | every 2 s while the tab is shown; pause, resume or ⌘R |
| Active | hides idle sessions; All shows them |
| Order | sessions in a lock chain (blocked or blocking) first, then running, idle in transaction and idle; longest first |
| Time | running query; open transaction when idle in transaction; time idle otherwise |
| Status | Blocked by pid (red), Blocking N (amber), Idle in transaction (amber), Waiting · event, Running, Idle |
| Cancel | `pg_cancel_backend(pid)`: stops the running query, the session stays connected |
| Kill | asks first, then `pg_terminate_backend(pid)`: closes the session and rolls back its transaction |
| Permission | other users' sessions need superuser or `pg_signal_backend`; their query text may read `<insufficient privilege>` |
| Row details | every field of the selected session |

## Query plans
| Rule | Value |
|---|---|
| Explain | ⌘E: `EXPLAIN (FORMAT JSON)` of the statement under the cursor; nothing runs |
| Analyze | ⌘⇧E: `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)`, sent as `BEGIN; …; ROLLBACK`, or inside an open transaction as `SAVEPOINT; …; ROLLBACK TO SAVEPOINT` |
| Statements | one at a time; an EXPLAIN typed in the editor is replaced; SELECT, WITH, INSERT, UPDATE, DELETE, MERGE, VALUES, TABLE, EXECUTE, CREATE … AS, DECLARE |
| Self time | the step's time minus its children's; under Gather the time per loop, else time × loops |
| Bar color | blue under 20% of the total, amber from 20%, red from 50%; the largest step gets a tinted row |
| Discards warning | rows removed by the filter ≥ 1,000 and ≥ 9× the rows kept (Analyze only) |
| Estimate warning | actual and estimated rows per loop differ ≥ 10× and the larger is ≥ 100; not for too-high estimates of a step a LIMIT stopped early |
| Disk warnings | Sort Space Type = Disk; Hash Batches > 1 |
| Columns | Self time always; Rows from 440 pt; the bar from 360 pt; Estimate (Analyze) from 640 pt |

## Updates
| Rule | Value |
|---|---|
| Source | `api.github.com/repos/carlrosell/tablemux/releases/latest`, asset `TableMux-<version>-macos-arm64.zip` (Linux: `-linux-x86_64.tar.gz` or `-linux-arm64.tar.gz`) |
| Automatic check | at launch, at most once every 24 h; failures stay silent; off with "Check every day" (prefs.json `check_updates`) |
| Manual check | "Check for updates" on the connection screen; shows "up to date" or the error |
| Offered when | the release's version (tag without `v`) is higher than the running one |
| Download | system curl, HTTPS only, 15 min limit, progress from the file size |
| Install check | `codesign --verify --deep --strict` with requirement: Apple-anchored, identifier `app.tablemux`, team `8JSX675783`; Info.plist version must equal the release version |
| Swap | unpacked with ditto into `.TableMux-update-<pid>` next to the app, then two renames; the old copy is removed |
| Refused when | not running from a .app bundle, macOS App Translocation (run from Downloads), or the folder isn't writable |
| Restart | `open -n` on the new app, then the old one quits |
| Linux | same check; the banner's Download opens the release page instead of installing |

## Look
| Value | Number |
|---|---|
| Interface fonts | macOS: the system font (SF Pro) and Menlo; Linux: the families fontconfig picks for `sans-serif` and `monospace` (DejaVu Sans when it can't say) |
| Shortcut labels | ⌘ ⇧ ↩ on macOS; Ctrl+ Shift+ Enter on Linux |
| Data font size | 11.3 pt (GPUI's text runs wider than egui's did, so this matches the old 12.5) |
| SQL font size | 12.5 pt |
| Sidebar font size | 13 pt |
| Row padding | 12 → row height 27 (11 + 12 + 4) |
| Alternating rows | on |
| Theme | opens in dark, with a light/dark switch |
