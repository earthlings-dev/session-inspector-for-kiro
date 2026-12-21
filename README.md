# Kiro Sessions Inspector

Find a prompt in your [Kiro](https://kiro.dev/) IDE or CLI history, open the conversation around it, and inspect the tool calls that followed. The desktop app reads your local session files and tracks activity, models, tokens, and credits across workspaces. Browsing and search need no server or Kiro CLI installation.

This fork pairs a Solid interface with a Rust backend that shares session metadata across views. You can browse workspaces while the dashboard calculates usage and the search index catches up.

[Build this fork](#build-from-source) · [Architecture](#architecture) · [Performance](#performance) · [Privacy and local data](#privacy-and-local-data) · [Upstream downloads](#upstream-downloads-and-updates)

> **Build from source to use this fork.** The linked installers and the in-app updater point to [the upstream project](https://github.com/kirodotdev-labs/session-inspector-for-kiro). Installing an upstream update can replace your local build.

## Inspect a session

Open the inspector on the machine where you use Kiro. The sidebar shows projects and sessions that match the global toolbar. Click a project name to open **Workspaces**, click its arrow to browse sessions and workflow runs, or check several projects to compare them. A project can still have a workflow run even if it has no remaining sessions.

1. Choose **Last week** and select two projects. The sidebar can order them by credits or reported tokens for that week. Use **Session order** to sort their conversations independently.
2. Open **Path rules**, choose **Exclude** and **Directory and descendants**, and enter `/projects/archive`. Review the match count before applying the rule. This excludes `/projects/archive/app` and keeps `/projects/archive-old`. **Starts with** matches both. Multiple include rules admit any matching path, and exclusions win. Disabled rules have no effect.
3. Use **Views** to save this selection with its rules, sort settings, and dashboard sections. **Reset** clears the current filters. Saved views and project definitions remain available.
4. In **Search**, enter a phrase such as `"retry budget"`. Choose prompts, replies, or all messages. **Tool calls** scans names and arguments in the selected files on demand. This can take longer on large histories. Archived results have excerpts only.
5. Click an excerpt to open the conversation. **Raw** shows the source text. **Rendered** formats headings, lists, tables, and code. Check the message types you want to see. **Tool calls** shows inputs, and **Tool results** lets you inspect output on expansion. Open a subagent inside its parent turn or choose **Side by side**. Use the prompt and error arrows or choose **Show markers** to jump from the colored marks beside the transcript. Use **Back** to return to the original view.
6. For a workflow step, use the bar above the transcript to move between steps or return to the launching session. The session ID menu copies the ID or a CLI resume command.

### Navigate and find messages

Click a column heading to sort the complete table, including rows below **Show more**. Click again to reverse the order. Missing measurements stay last. The sidebar has independent project and session orders.

Use **Tool results** in the top toolbar to include or exclude categories such as `http forbidden` and `http unauthorized`. Rules apply to individual tool calls. Other calls, prompts, replies, and recorded usage remain visible. Use **More → Has failures** to restrict sessions to those with failures left after filtering.

Long messages start with a preview. Choose **Expand message** for one block or **Expand messages** for the conversation. Copy and Find use the full text. Terminal updates link to their command when the running process and the update share an explicit terminal ID.

**Workspaces** compares directories in the active selection. Switch to **Combined projects** to compare local groups instead. Click a row name to open the scoped dashboard. With multiple paths selected, the trend chart follows the first six items in table order. For a previous-period comparison, turn on **Compare prior** in Overview and choose a period other than **All time**.

**Sessions** opens the filtered conversation list. **Find in conversation** searches visible content and jumps between matches with `Enter` and `Shift+Enter`. Choose **Include hidden and nested** to inspect hidden blocks and linked child traces temporarily. Clearing Find restores the checked categories. **Errors only** narrows the checked types. **System events** shows recorded permission and context changes. The metadata header can collapse independently of the message toolbar.

| Shortcut | Action |
| --- | --- |
| `Ctrl/Cmd+1` through `Ctrl/Cmd+6` | Open Overview, Workspaces, Sessions, Search, Analyze, or Tokens in order. |
| `Alt+Left` and `Alt+Right` | Move through navigation history, including date and project drill-downs. |
| `Ctrl/Cmd+K` | Find a destination, project, saved view, or session. |
| `Ctrl/Cmd+B` | Toggle the sidebar. |
| `Ctrl/Cmd+F` and `Ctrl/Cmd+Shift+F` | Find locally or switch to full-text Search. |
| `Ctrl/Cmd+Z` | Undo a project organization change outside text fields in Manage Projects. |

### Organize projects

Check multiple projects and choose **Merge selected** in the sidebar. Right-click a project or open its three-dot menu for merge, rename, and management actions. **Manage Projects** starts scoped to your sidebar selection when one exists. Turn off **Current scope only** to add other directories. Checking paths in the manager leaves the sidebar selection alone.

Open **Manage Projects** from the gear or choose **Manage** in the sidebar. Search for a path, check it, and search again to add paths from another result list. The input’s clear button keeps the checked paths. **Clear all** resets both the checks and the management search. **Current scope only** restricts the inventory. Use **Merge** to name a group, **Pin** to move it up, or **View** to navigate to it. **Detach** returns one path to the list. **Split all** restores all members. **Rename / edit** changes membership, including moving paths from another group. The inspector applies path rules to the original directories before grouping them. New sessions under an existing member path join the group automatically.

For example, select only `/projects/api` in the sidebar, turn off **Current scope only** in Manage Projects, and merge that directory with `/projects/web`. A partial checkbox appears beside the group. The reports still include only `/projects/api`. Check the whole group to include both directories, or expand it to choose individual members. Undoing a merge or split leaves the current selection alone. Use **Clear selection** in the sidebar to return to all projects.

The inspector saves project names, memberships, pins, filter settings, saved searches, and saved views in local webview storage. These changes leave Kiro's session files, workspace paths, and resume locations intact. A saved search includes its text. Clear sensitive searches with the adjacent remove button.

### Read usage and activity

**Overview** shows individual sessions for a single project and a comparison across several projects. Use **Customize** to choose sections. Select a heatmap cell or trend bar to open its sessions. The calendar keeps weekdays on the vertical axis. Up to seven days use hourly columns, and longer ranges use calendar weeks with date, month, or year labels. **Time of week** combines the same weekday and hour across dates. Select a cell to choose a contributing date. Hatched cells indicate missing measurements. Dates follow the machine's local calendar. A session that spans several days counts once in the period and can appear on several days. Where an event time is unavailable, the inspector uses the session activity date. An open conversation retains its full history for context.

**Tokens** appears when the current selection contains positive input, output, or total token counts. Histories with only absent or zero counters omit the token columns and tab. Cache and reasoning details do not increase the total. Kiro stream estimates appear separately. Credits and context occupancy cannot establish a token count.

**Credits** sums recorded metering entries. The timeline shows the amount attributed to each execution. The inspector never prices JSON, tool output, or message length. Local records may contain estimates or omit usage, so the total can differ from an account statement.

**Efficiency** calculates rates from sessions that report both quantities. The review list flags repeated commands, failed tools, frequent compactions, high context use, and unusually expensive or long sessions. High credit rates use the 95th percentile within each model when at least five observations exist. Select a flagged session to investigate.

The permission display distinguishes automatic approvals, automatic acceptance of file edits, and manual review. A session can show multiple recorded modes. A missing policy appears as **Permission mode · Not recorded** in the transcript and **Unknown** in the aggregate breakdown. Agent names and interaction styles are separate fields.

### Refresh and recover

| Control | What changes |
| --- | --- |
| **Live** | Indicates monitoring health. The transcript follows new messages at the bottom and offers a jump button when you scroll up. |
| **Indexing** or **Indexed** | Open progress, pause or resume the queue, retry failed files, or inspect recent runs. Opening this menu causes no refresh. |
| **Refresh search index** (circular arrow) | Request an incremental refresh. A running pass handles repeated clicks. |
| **Gear → Index & Data Health** | Shows source availability, the latest check, index counts, and gaps in the selected measurements. |
| **Settings → Update search index** | Updates new and changed messages, keeps archived matches, and reruns the current search. |
| **Settings → Rebuild index** | Clears the index and repopulates it from files still on disk. **Archived matches are lost.** |
| **Index & Data Health → Review files** | Inspect failed sessions after indexing stops. A surviving header or shared IDE list entry can point to a missing transcript even after a rebuild. Retry failed reads first. |
| **Prune** | Moves the selected session's metadata and any remaining log to adjacent files ending in `.inspector-pruned`. Removes its cached measurements and indexed text. Only the matching entry moves out of a shared IDE list. |
| **Restore** | Returns pruned files to their original locations. Existing files take precedence. A missing log stays missing. |
| **Delete permanently** | After confirmation, deletes the listed metadata and remaining log, including pruned files if selected. This cannot be undone. Other sessions and separate execution logs stay in place. |
| **Settings → Show non-unified sessions** | Chooses all formats or only Unified sessions in the global toolbar. |

<details>
<summary>Watch the upstream product tour</summary>

![The upstream app shows three workspaces, CLI v2, IDE, and unified sessions, an expanded tool call, search results, and analysis settings.](docs/media/kiro-sessions-inspector-demo.gif)

</details>

## Architecture

The [upstream app at `42fbb2b`](https://github.com/kirodotdev-labs/session-inspector-for-kiro/tree/42fbb2b6ad2b3680fc6b7e0cda4617e80a6d5b97) uses React, Tailwind CSS, Vite, and pnpm. This fork uses Solid 2, TypeScript, and vanilla-extract, with Bun handling development, type checking, testing, and bundling.

Tauri 2 connects the [views](src/components/) to [Rust commands](src-tauri/src/backend/commands.rs) through [typed bindings](src/lib/api.ts). Solid keeps settings, updates, and the active analysis in [one application context](src/lib/application.ts), so you can switch views while a report runs.

At launch, the desktop starts an incremental index update in the background. The sidebar lists sessions from disk, while Search reads the latest committed text in SQLite. Opening a result loads the transcript from Kiro's files.

```text
Kiro files ──▶ Session catalog ─┬─▶ Workspaces and workflow runs ──▶ Sidebar
                                ├─▶ Changed measurements ──────────▶ Filters ──▶ Overview, Workspaces, Sessions, Tokens, and Analyze
                                └─▶ Indexer ──▶ SQLite FTS5 ───────▶ Search

Sidebar or search result ──▶ Session files ──▶ Transcript reader ──▶ Session view
```

### One catalog for concurrent readers

Upstream caches CLI metadata and reads unified traces for usage during discovery. Here, the [catalog](src-tauri/src/backend/sessions/catalog.rs) shares one scan of IDE, legacy CLI, and unified headers across concurrent requests. It indexes sessions by ID and workspace, resolves workflow membership once per scan, and defers usage calculations until a reader needs them. Workflow steps with missing credit totals can still require a trace read.

The desktop [watcher](src-tauri/src/backend/sessions/live.rs) collects native file notifications. The [inspector](src/lib/inspector.ts) batches them over 180 ms and checks the inventory periodically and on focus. If a watch cannot be registered, the fallback interval varies from 1.5 to 8 seconds. Monitoring with both roots available uses a 30-second reconciliation interval. A known CLI append can reuse the header generation and send only changed measurements. Child updates invalidate the corresponding child trace. The backend [queue](src-tauri/src/backend/search/progress.rs) combines pending session IDs and schedules one writer. [Shared filters](src/lib/scope.ts) compute membership and period totals before sorting. Search applies the selected IDs and time bounds before pagination. An analyst run freezes its allowed sessions and dates for the seed report and each MCP lookup.

The catalog expires 30 seconds after a scan finishes. The next request starts a new scan, and manual refresh bypasses the wait. Both paths reuse headers whose file size and modification time match. The [dashboard](src-tauri/src/backend/sessions/dashboard.rs) can also reuse saved IDE execution summaries and usage from fully indexed unified traces after checking the files.

Tauri runs blocking reads off the UI thread. Bulk operations share a [process-wide reader budget](src-tauri/src/backend/parallel.rs) based on available logical CPUs, reserving one on multicore hosts. [Local statistics](src-tauri/src/backend/analysis.rs) select sessions by activity first, summarize up to 512 at a time, and combine the results in input order.

### What happens when Kiro appends a message

Upstream tracks a byte offset but reads the whole changed trace into memory. This fork's [indexer](src-tauri/src/backend/search/indexer.rs) checks the file identity and samples the first and last blocks of the previously indexed portion of the file. If the [checkpoint](src-tauri/src/backend/search/checkpoint.rs) matches, it seeks to the saved offset and parses new, complete JSONL records. A partial final line waits for its newline. Truncation, a failed checkpoint match, or a changed IDE session file triggers a fresh read of that session.

Readers stream completed results through a bounded queue. The writer collects up to 128 results and closes a batch early after 4 MiB of text or a short wait. A single large session can exceed that threshold. The writer commits messages, a row ID lookup, timestamps, metadata, and cursors together. A statement failure rolls the batch back before retrying with per-session savepoints. A resumable migration builds the lookup for existing messages in groups of 8,192 rows. Replacement deletes only the mapped rows for that session. A full rebuild recreates the full-text table. Searches can read committed batches during indexing.

### Opening a long conversation

For CLI and unified sessions, Rust reads events one line at a time. For legacy IDE sessions, it loads the executions the conversation references. The [reader](src-tauri/src/backend/reader.rs) keeps recent transcript generations in process memory and sends an outline to the [session view](src/components/SessionView.tsx). Visible pages request groups of 20 messages. Large tool outputs load separately when expanded. A live update can reuse the unchanged prefix. Child transcripts load independently on demand. If you switch sessions while a request is pending, [request tracking](src/lib/useLatestRequest.ts) keeps the old response or error from replacing your new selection.

Solid renders message groups near the viewport. As you scroll, it replaces distant groups with placeholders that preserve their measured height. Groups with focus or selected text stay mounted. Expanded actions retain their state when they return to the viewport. In the browser fixture, dispatch a `fixture-append` event on the window to simulate an incoming message. The unread count should grow while the reader stays at the same position.

## Performance

The [reference benchmark](docs/PERFORMANCE.md#reference-measurements) compares the original readers with the four-worker implementation, including dependency updates. These are median backend times across 20 release-mode runs with 1,000 generated sessions on Linux `tmpfs`. Each run used a fresh process, and the operating system could cache the files. The timings exclude fixture creation, desktop rendering, and Kiro CLI execution.

| Operation | Original readers | Four workers |
| --- | ---: | ---: |
| First sidebar request | 18.94 ms | 5.52 ms |
| Repeat sidebar request | 1.50 ms | 0.13 ms |
| First dashboard request | 4.41 ms | 6.29 ms |
| Repeat dashboard request | 3.23 ms | 1.13 ms |
| Open a 400-message transcript | 4.26 ms | 1.28 ms |
| Rebuild the search index | 202.64 ms | 79.66 ms |
| Search for a newly appended message | 0.63 ms | 0.70 ms |
| Compute the local weekly overview | 313.09 ms | 4.54 ms |

Deferring usage calculations makes the sidebar available sooner and shifts some work to the first dashboard request, which took longer at this size. Median query time rose slightly and stayed below a millisecond. The largest improvement came from reusing the catalog for every session in the weekly overview.

At **10,000 sessions**, median rebuild time fell from **4.59 s to 0.84 s**, and median peak resident memory for the benchmark process fell from **25.1 MiB to 19.9 MiB**. An unchanged refresh parsed zero traces. After one 49-byte append, the parser consumed just those 49 bytes. Refresh still checks file metadata and reads the checkpoint boundaries on append.

To run the [mixed-history benchmark](src-tauri/src/backend/performance.rs) on Linux or macOS, install the [build prerequisites](#build-from-source) and dependencies first. It creates temporary sessions and a separate SQLite database without opening your history or calling a model.

```bash
bun run build
KIRO_BENCH_SESSIONS=1000 cargo test --workspace --release mixed_history -- --nocapture
```

The test prints microseconds and parsed byte counts for the current build. See [the measurement guide](docs/PERFORMANCE.md) for worker counts, 95th percentiles, and a separate browser exercise.

## Privacy and local data

Browsing, dashboards, search, and the `stats` command run locally. The app stores its SQLite database in `dev.kiro.sessions-inspector/search/index.sqlite` under your system's application data directory. Search indexes prompt and reply text and skips tool calls and results. The same database caches measurement summaries with tool names, durations, outcomes, and counts. The [CLI replay buffer](src-tauri/src/backend/search/indexer/replay.rs) can reuse a validated prefix and share newly parsed text with search. It lives in memory only.

**Removing a session outside the inspector leaves its indexed text searchable.** After an incremental refresh, an archived result still shows snippets, but you can no longer open its transcript. **Settings → Rebuild index** drops all archived results. **Prune** and **Delete permanently** remove the selected failed sessions from search directly.

### Optional analysis with Kiro CLI

Install and authenticate Kiro CLI, choose projects and dates in the toolbar, open **Analyze**, choose a voice, and select **Run analysis**. Live refresh never starts a report. The standalone CLI retains its day, week, and month windows. Set **Settings → kiro-cli → Binary path** if the app cannot find `kiro-cli`.

**Analysis uses Kiro's model service and may consume credits.** Kiro CLI receives usage and tool outcome statistics. Through the app's local [Model Context Protocol (MCP) tools](src-tauri/src/backend/mcp.rs), the analyst can request session details, including your original prompts. That information enters the model context. The tools exclude raw tool inputs and outputs.

The app saves HTML reports and their metadata under `dev.kiro.sessions-inspector/analyses/` in the same application data directory. Review reports, screenshots, and excerpts for sensitive information before sharing them.

### Supported session formats

| Format | Default location |
| --- | --- |
| Legacy IDE | `User/globalStorage/kiro.kiroagent/workspace-sessions/` under Kiro's configuration directory |
| Legacy CLI (v2) | `.kiro/sessions/cli/` in your home directory |
| Unified IDE + CLI (v3) | `.kiro/sessions/` in your home directory |

The [path resolver](src-tauri/src/backend/sessions/paths.rs) looks for Kiro's IDE configuration under `Library/Application Support/Kiro/` in your home directory on macOS, `%APPDATA%\Kiro\` on Windows, and `Kiro/` in your user configuration directory on Linux (normally `.config/` in your home directory). The Windows IDE location remains unverified. Changes to Kiro's file formats may require an app update.

## Build from source

### Prerequisites

- [Bun](https://bun.com/docs/installation) **1.4.5+** with native `check` and `lint` commands. Confirm both appear in `bun --help`.
- The stable [Rust toolchain](https://www.rust-lang.org/tools/install) **1.100+**.
- The [Tauri platform prerequisites](https://v2.tauri.app/start/prerequisites/) for your operating system, including Xcode Command Line Tools on macOS, Microsoft C++ Build Tools and WebView2 on Windows, or WebKitGTK and the required system libraries on Linux.
- On Linux, including WSL, install `pkg-config` and the OpenSSL development files (`libssl-dev` on Debian and Ubuntu). The updater uses the Linux certificate store.

```bash
git clone https://github.com/earthlings-dev/session-inspector-for-kiro.git
cd session-inspector-for-kiro
bun install
bun run tauri dev
```

The desktop window opens on the dashboard and lists discovered workspaces in the sidebar. On Linux with `WSL_DISTRO_NAME` set, the app skips the system tray and quits when you close the main window.

For a local release executable, run `bun run tauri build --no-bundle`. To build native installers, see the [release and updater guide](docs/RELEASING.md) for signing requirements and run `bun run tauri build` on each target operating system. The installers go to `src-tauri/target/release/bundle/`.

### Local statistics from the terminal

The [same executable](src-tauri/src/main.rs) can print a JSON overview without opening the desktop or contacting Kiro's model service. From the repository root, build the frontend first because the Rust crate embeds `dist/`.

```bash
bun run build
cargo run -p app -- stats --window week
```

Use `day`, `week`, or `month` to change the window. The JSON includes session counts, total credits, model usage, and tool outcomes. The separate `analyze` command runs the [optional Kiro CLI analysis](#optional-analysis-with-kiro-cli) and prints the saved report path.

### Development commands

Run these commands from the repository root. The browser modes use no native session files.

| Command | Purpose |
| --- | --- |
| `bun run tauri dev` | Run the desktop app with live frontend updates |
| `bun run dev` | Serve the frontend alone at `http://localhost:5173/` |
| `bun frontend.ts fixture` | Open `http://localhost:5174/` and select **Example → Long conversation** to explore 1,000 fictional messages and a subagent |
| `bun run preview` | Serve the production files from `dist/` at `http://localhost:4173/` after a build |
| `bun lint` | Lint the project with Bun and the rules in `bunfig.toml` |
| `bun check` or `bun run typecheck` | Type-check the project with Bun, Solid JSX, and browser types |
| `bun run build` | Type-check the app, build integration, and tests, then bundle Solid and extracted CSS with Bun |
| `bun test` | Test frontend request ordering and workflow lookup |
| `cargo test --workspace` | Run the Rust backend, executable, MCP, and release tool tests after `bun run build` |
| `cargo test -p scripts` | Run just the offline tests for the Rust release tools |

[`frontend.ts`](frontend.ts) runs the development server, fixture, preview, and production build. The development server and production build use `@earthlings/solid-bun-plugin` to compile components and `@earthlings/vanilla-extract-plugin-bun` to extract CSS from [`.css.ts` files](src/styles/). Only the development server enables Solid component refresh. [`tsconfig.json`](tsconfig.json) sets strict `ESNext` options. The `check` script supplies Solid JSX and browser types to Bun's built-in checker with `--no-script`.

The [Cargo workspace](Cargo.toml) contains the Rust 2024 [desktop app](src-tauri/) and [release tools](scripts/). Both inherit the workspace lint rules. Use `cargo +nightly fmt --all` for formatting, `cargo check --workspace --all-targets --all-features` for type checking, and `cargo clippy --workspace --all-targets --all-features -- -D warnings` for linting.

With [just](https://just.systems/) and [cargo-nextest](https://nexte.st/) installed, `just test-all` builds the frontend and runs the Rust tests and doctests. The [optional recipes](justfile) for coverage, dependencies, and cross-compilation use `cargo-llvm-cov`, `cargo-audit`, `cargo-deny`, `cargo-machete`, `cargo-udeps`, `cargo-hack`, `cargo-edit`, `cargo-outdated`, and `cargo-zigbuild`.

For Rust mutation testing, run `cargo mutants` from the repository root. The temporary workspace includes the desktop bundle's license files and skips files ignored by Git.

## Upstream downloads and updates

These installers come from [upstream releases](https://github.com/kirodotdev-labs/session-inspector-for-kiro/releases). For the architecture and performance changes described here, [build this fork from source](#build-from-source).

[macOS Apple Silicon](https://github.com/kirodotdev-labs/session-inspector-for-kiro/releases/latest/download/Kiro-Sessions-Inspector-macOS-Apple-Silicon.dmg) · [macOS Intel](https://github.com/kirodotdev-labs/session-inspector-for-kiro/releases/latest/download/Kiro-Sessions-Inspector-macOS-Intel.dmg) · [Windows x64](https://github.com/kirodotdev-labs/session-inspector-for-kiro/releases/latest/download/Kiro-Sessions-Inspector-Windows-x64.exe) · [Linux x64 AppImage](https://github.com/kirodotdev-labs/session-inspector-for-kiro/releases/latest/download/Kiro-Sessions-Inspector-Linux-x64.AppImage)

Upstream macOS builds use ad hoc signing and lack notarization. Windows installers are unsigned. Your operating system may warn or block installation. Follow your organization's security policy.

The desktop app checks the [configured upstream feed](src-tauri/tauri.conf.json) on launch and when you choose **Settings → Check for updates**. Checking requires GitHub access. **Install & restart** applies the offered upstream build. To stay on this fork, rebuild from its source when you want to update.

## Documentation and contributing

- [Contributing guidelines](CONTRIBUTING.md) and [Code of Conduct](CODE_OF_CONDUCT.md)
- [Release and updater guide](docs/RELEASING.md) and [upstream build history](https://github.com/kirodotdev-labs/session-inspector-for-kiro/actions/workflows/release.yml)
- [Performance methodology and reference measurements](docs/PERFORMANCE.md)

For issues specific to this fork, include the commit, operating system, and steps to reproduce. Use the [upstream issue tracker](https://github.com/kirodotdev-labs/session-inspector-for-kiro/issues) for bugs reproducible in an upstream release. Redact private prompts, paths, credentials, and tool output from attachments.

Report security concerns through the [private reporting instructions](CONTRIBUTING.md#security-issue-notifications).

## License

[Apache-2.0](LICENSE) · [Notices](NOTICE) · [Third-party licenses](THIRD-PARTY-LICENSES)
