<p align="center">
  <img src="app/assets/tablemux-wordmark-dark.png" alt="TableMux" width="480">
</p>

<p align="center">
  A fast, native PostgreSQL client for Apple Silicon Macs and Linux.
</p>

<p align="center">
  <a href="https://github.com/carlrosell/tablemux/releases/latest"><strong>Download the latest release</strong></a>
</p>

---

TableMux is a small desktop app for browsing, editing and querying PostgreSQL
databases. It's written in Rust with [GPUI](https://www.gpui.rs), the UI framework
behind the Zed editor, and the [GPUI Kit](https://gpui-kit.com) components, and ships
as a single ~12 MB download.

## Features

- **Connections:** save connections with a name, color and tag (local, development,
  testing, staging, production), or paste a `postgres://` URL to fill the form.
  Supports SSL from off to verify-full (checked against the system's trusted certificates
  or your provider's CA file) and startup commands that run right after connecting.
- **SSH tunnels:** reach databases behind a bastion host. TableMux uses the system's
  `ssh`, so `~/.ssh/config` names, the SSH agent, keys and `known_hosts` all work as
  they do in a terminal.
- **Browse and edit data:** page through tables and views, sort, and filter with
  operators from `=` and `IN` to `ILIKE`, `BETWEEN` and raw SQL. Edits, new rows and
  deletes are held until you save them together with ⌘S in one transaction.
- **Follow foreign keys:** foreign-key values end in an arrow that opens the row they
  point to, filtered and selected, in a tab of its own. Row details lists the tables that
  point at the selected row, one click away.
- **Multi-select and bulk editing:** select rows with ⌘-click, ⇧-click, ⇧↑↓ or ⌘A,
  then edit one cell or a field in Row details to change that column in every
  selected row. Set NULL, Duplicate, Delete and Copy work on the whole selection.
- **Table structure:** columns, types, defaults, primary and foreign keys, indexes,
  constraints and triggers. Add a column, double-click one to rename it or change
  its type, default, NOT NULL or comment, and right-click to drop it. Add indexes
  (unique, partial, any method, optionally CONCURRENTLY) and drop them. The SQL is
  shown before it runs.
- **SQL editor:** syntax highlighting, autocomplete for tables, columns (also through
  aliases such as `c.`), schemas, functions and keywords, run the current statement or
  the whole script, and get one result tab per statement.
- **Query plans:** **Explain** shows how Postgres will run a statement as a tree of
  steps; **Analyze** runs it and shows each step's real rows and share of the time, with
  the slowest step highlighted and warnings for filters that discard most rows, row
  estimates that are far off, and sorts or hashes that spill to disk. Analyze rolls
  back the statement's changes, also inside a transaction you opened.
- **Export to CSV:** a table exports every row that matches its filters, in its sort
  order, streamed straight to a file in Downloads, so millions of rows are fine. Progress
  and a Stop button show while it runs. A query exports its result.
- **Import from CSV:** drop a CSV file on a table, or use its import button. TableMux
  guesses the separator and header, matches the file's columns to the table's by name,
  and shows the first rows as they will land. The file streams in with `COPY` as one
  statement, so a bad row changes nothing, and the error names that row.
- **Server activity:** a live list of every session on the server, refreshed every two
  seconds on a connection of its own: who is running what, for how long, and which
  session is blocking which. Cancel a running query or kill a session (after a
  confirmation) from the row.
- **Query history:** every query you run is kept per connection, also after you quit,
  grouped by day. Search it, double-click one to open it in a new query, or remove it.
- **Extras:** row detail panel, statement console, quick open (⌘P), and dark and light
  themes.

## Install

### Mac

Requires a Mac with Apple Silicon (M1 or newer) and macOS 11 or later.

1. Download `TableMux-<version>-macos-arm64.zip` from the
   [latest release](https://github.com/carlrosell/tablemux/releases/latest) and
   double-click it.
2. Drag **TableMux** into your Applications folder and open it.
3. The app is signed and notarized by Apple. The first time, macOS asks you to
   confirm opening an app downloaded from the internet. Click **Open**.

### Linux

Runs on x86_64 and arm64 desktops with glibc 2.35 or newer (Ubuntu 22.04, Debian 12,
Fedora 36 and later), on X11 or Wayland.

1. Download `TableMux-<version>-linux-x86_64.tar.gz` (or `-linux-arm64.tar.gz`) from
   the [latest release](https://github.com/carlrosell/tablemux/releases/latest).
2. Unpack it and run the installer, which needs no sudo:

   ```sh
   tar -xzf TableMux-*-linux-*.tar.gz
   ./TableMux-*-linux-*/install.sh
   ```

3. Open **TableMux** from your app menu, or run `~/.local/bin/tablemux`.

To update, do the same with the new download. `install.sh --remove` uninstalls it.

### Updates

From 0.4, TableMux checks GitHub for a new release once a day when it starts, and
shows a banner on the connection screen when one is out. **Install and restart**
downloads it, checks that it's signed by the same developer, replaces the app and
reopens it. Use **Check for updates** under the TableMux logo to check now, and
untick **Check every day** to stop the automatic check. The check only asks GitHub
for the latest release; nothing about you or your databases is sent. Version 0.3
and earlier need updating by hand once. On Linux the banner's **Download** button
opens the release page instead; install the new version as above.

## Keyboard shortcuts

On Linux, Ctrl takes the place of ⌘.

| Shortcut | Action |
|---|---|
| ⌘P | Open anything (tables, views, functions) |
| ⌘T | New SQL query |
| ⌘↵ | Run current statement or selection |
| ⌘⇧↵ | Run all statements |
| ⌘E | Explain the current statement (without running it) |
| ⌘⇧E | Analyze: run it and show real timings, then roll back |
| ⌃Space | Show autocomplete; ↑↓ to choose, Tab or ↩ to insert, Esc to close |
| ⌘S | Save pending changes |
| ⌘-click / ⇧-click | Add a row to the selection / select a range |
| ⇧↑ / ⇧↓ | Grow the selection |
| ⌘A | Select every row on the page |
| ↩ | Edit the focused cell (in every selected row) |
| ⌫ | Delete the selected rows |
| ⌘C | Copy the cell, or the selected rows |
| ⌘R | Refresh |
| ⌘F | Show or hide filters |
| ⌘K | Switch database |
| ⌃⌘[ / ⌃⌘] | Show data / structure |
| ⌘⇧C | Show or hide the console (log of statements run) |
| ⌃Tab | Next tab |
| ⌘W | Close tab |

## Where your data lives

Connections and preferences are stored only on your computer, in
`~/Library/Application Support/TableMux/` on a Mac and `~/.config/TableMux/` on
Linux. Saved passwords, including SSH passwords
and key passphrases, go in your macOS Keychain as items named **TableMux:** followed
by the connection name. Choose **Ask every time** in a connection's password setting
if you'd rather not save one. Versions before 0.4 kept passwords in
`connections.json`; TableMux moves them to the Keychain the first time it starts.

On Linux, saved passwords go in your desktop keyring (GNOME Keyring, KWallet or
another Secret Service). Without one, they stay in `connections.json`, readable only
by you.

## Build from source

You need [Rust](https://rustup.rs). The pinned toolchain in
`app/rust-toolchain.toml` installs automatically on the first build.

```sh
cd app
cargo run --release
```

To build the distributable app bundle and zip:

```sh
cd app
./package-macos.sh
# → dist/TableMux.app
# → dist/TableMux-<version>-macos-arm64.zip
```

The script reads the version from `app/Cargo.toml`, builds for
`aarch64-apple-darwin` and generates the icon set. It then signs the app with the
first **Developer ID Application** certificate in your keychain, notarizes it with
Apple and staples the ticket. That needs a notarytool keychain profile, created once:

```sh
xcrun notarytool store-credentials tablemux --apple-id <email> --team-id <TEAMID>
```

| Variable | Effect |
|---|---|
| `SIGN_IDENTITY` | Sign with a specific certificate instead of the first Developer ID |
| `NOTARY_PROFILE` | Use a different notarytool profile (default `tablemux`) |
| `NOTARIZE=0` | Sign but skip notarization |

Without a Developer ID certificate the app is signed ad hoc, and other Macs show
the **Open Anyway** prompt on first launch.

On Linux, install a C compiler, `pkg-config`, the OpenSSL headers and the libraries
GPUI draws with (on Debian and Ubuntu:
`sudo apt install build-essential pkg-config libssl-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libfontconfig-dev libfreetype-dev libvulkan1`),
then:

```sh
cd app
./package-linux.sh
# → dist/TableMux-<version>-linux-<arch>.tar.gz
```

The [Linux workflow](.github/workflows/linux.yml) runs the tests, packs both
architectures on every push and attaches them to each published release.

## Project layout

| Path | What's there |
|---|---|
| `app/src/ui/` | The window, drawn with GPUI: one file per part (start screen, connection form, toolbar and sidebar, table tab, query tab, dialogs…) |
| `app/src/ui/state.rs` | The workspace's state and actions, apart from drawing |
| `app/src/ui/grid.rs` | The data grid |
| `app/src/db.rs` | PostgreSQL connection, catalog queries, paging and saving |
| `app/src/sql.rs` | Statement splitting, SQL coloring, filter SQL, CSV |
| `app/src/import.rs` | CSV import: reading, guessing, column matching, streaming |
| `app/src/model.rs` | Saved connections and preferences |
| `app/src/tunnel.rs` | SSH tunnels through the system `ssh` |
| `app/src/update.rs` | In-app updates from GitHub Releases |
| `app/src/ui/theme.rs`, `widgets.rs` | Colors, fonts and widgets for both themes |
| `app/src/bench.rs`, `app/bench/` | The benchmark mode and the scripts that measure and screenshot the app |
| `app/MECHANICS.md` | The exact rules the app follows (paging, filters, editing, fonts) |

## Limitations

- Prebuilt apps are for Apple Silicon Macs and Linux; there's no Windows build yet.
- On Linux, updates are installed by hand from the download.
- Constraints can only be changed with a SQL query.
- Rows can only be edited or deleted in tables with a primary key.
