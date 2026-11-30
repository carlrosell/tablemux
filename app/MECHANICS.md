# How the original works (PostgreSQL part) — notes for this rebuild

Sources: the installed app at /Applications/TablePlus.app (main program, its PostgreSQL
and SQL frameworks, the interface files), and the app's own saved preferences on this
computer. Ghidra's decompiler was not available on this machine (its macOS download
lacks the native decompiler), so code was read with the built-in decompiler, strings and
cross-references. Nothing here is copied code; these are the rules the rebuild follows.

## Connections
| Rule | Value | Source |
|---|---|---|
| Saved per connection | name, status colour, tag ("Enviroment"), host/socket, port, user, password mode, database, SSL mode, limit rows, show system schemas, startup (bootstrap) commands | serializer `sub_100421808` (0x100421808) keys `DatabaseHost`, `DatabasePort`, `DatabasePasswordMode`, `LimitRowsReturned`, `ShowSystemSchemas`, `StartupCommands`, `statusColor`, `tLSMode` |
| Default status colour | #F8F8F8 | value most saved connections carry in the original's Connections.plist |
| Tags | local, development, testing, staging, production | local/staging/production observed in saved connections; development/testing estimated |
| Password modes | store, ask every time, no password | PostgreSQLForm.nib labels "Store in keychain", "Ask every time", "No password" (rebuild stores in a private file, not the keychain) |
| SSL modes | disable / preferred / required | PostgreSQLForm.nib "SSL mode"; PostgreSQL framework strings `sslmode`, `verify-ca`, `verify-full` (verify modes not in this version) |
| Bootstrap commands | run right after connecting | PostgreSQLForm.nib "The SQL commands that will be executed after the connection is established" |
| Import from URL | postgres:// address fills the form | ImportConnectionURLWindow.nib |

## Browsing tables
| Rule | Value | Source |
|---|---|---|
| Rows per page when a connection sets 0 | 1000 | the person's instruction; the original reads `LimitRowsReturned` per connection (string 0x1006fe7f0, used by 0x100421808 and 0x1004239dc) |
| Page query | `SELECT * FROM "schema"."table" [WHERE …] [ORDER BY …] LIMIT n OFFSET m` | SQL framework `LIMIT`; PagingPopover.nib "Limit"/"Offset" |
| Row count | planner estimate (`reltuples`) for large unfiltered tables, exact `count(*)` otherwise | PostgreSQL framework query `select reltuples::int8 as count from pg_class …`; preferences `IsCountRowExactly`, `EstimatedRowThreshold` (0x1006ef160, used by 0x1001ac494). The rebuild's 100,000-row cut-over is estimated |
| Item list | tables, views, materialized views, functions, sequences per schema; system schemas hidden unless asked | PostgreSQL framework queries on information_schema.tables / pg_class relkind 'm' / pg_proc; LeftSidebarController.nib "Load system schemas", "Show function section", "Show sequence section" |
| Filter operators | =, <>, <, >, <=, >=, IN, NOT IN, IS NULL, IS NOT NULL, BETWEEN, NOT BETWEEN, LIKE, ILIKE, Contains, Not contains, Has prefix, Has suffix, Raw SQL; "Any column" | PostgreSQL framework strings `ILIKE`, `IS NOT NULL`, `NOT BETWEEN`; main program "Contains - Case insensitive" (0x1006f36b0, used by 0x100250dac and 0x10044ae7c); TableDataController.nib "Any column", "Raw SQL" |
| Contains / prefix / suffix | case-insensitive (ILIKE) | default variant listed first in the original ("… - Case insensitive"); estimated as the default |
| Several filters | AND by default, OR optional | TableDataController.nib "Apply All Checked Filters with AND - Default" / "…with OR" |
| Editing | changes are held (yellow), new rows green, deleted rows red, then saved together with ⌘S in one transaction; Discard drops them | TableDataController.nib "Add Row", "Duplicate", "Delete", "Set Value"; colours estimated |
| Rows are found by | primary key; without one, edits and deletes are refused | estimated (the original warns similarly) |

## Structure
Columns (name, type, nullable, default, primary key, foreign key, comment), indexes,
constraints and triggers, from pg_catalog / information_schema — same sources the
original's PostgreSQL framework queries. Read-only in this version.

## SQL editor
| Rule | Value | Source |
|---|---|---|
| Run current statement (or selection) | ⌘↵ | preference `TPShortcutRunCurrentQuery` keyCode 36 + ⌘ |
| Run all | ⌘⇧↵ | `TPShortcutRunAllQueries` keyCode 36 + ⌘⇧ |
| Show data / structure | ⌃⌘[ / ⌃⌘] | `TPShortcutShowTableData` keyCode 33, `TPShortcutShowTableStructure` keyCode 30, modifiers ⌃⌘ |
| Several statements | one result tab each ("Split results into Tabs"), stop at the first error ("Return on Error") | QueryController.nib |
| Statement splitting | `;` outside quotes, comments and $$ blocks | estimated |

## Look
| Value | Number | Source |
|---|---|---|
| Data font size | 11 pt (drawn at 12.5 in egui, which renders smaller) | preference `DataFontSize` |
| SQL font size | 11 pt (drawn at 12.5) | `SQLFontSize` |
| Sidebar font size | 13 pt | `LeftSidebarFontSize` |
| Row padding | 12 → row height 27 (11 + 12 + 4 for the roomier redesign) | `DataRowPadding`; height formula estimated |
| Alternating rows | on | `DisableAlternatingRows = 0` |
| Theme | light in the original; the rebuild opens in dark and has a light/dark switch (the person asked for a premium redesign) | `ThemeKitTheme = LightTheme` |
