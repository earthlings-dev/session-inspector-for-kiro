# Session performance plan

The first useful screen is a browsable workspace list. A user should be able to open a session while the dashboard is loading or the search index is catching up. Browsing, indexing, and statistics stay local. Running the analyst remains an explicit action.

## Measurements

### What the benchmark reads

The benchmark creates fictional Kiro sessions from scratch. It never reads your Kiro history or opens your search index. The Rust test writes IDE, legacy CLI, and unified files, including a long conversation, a workflow step, and tool results. A child process uses temporary home, configuration, and data directories. The app's production readers and a real SQLite database process those files. The test removes the temporary tree when the child finishes.

These timings measure the backend on generated files. They do not measure a user's own sessions, desktop startup, WebView rendering, or WSL2 performance. Use a separate desktop measurement for those questions. No benchmark starts Kiro CLI or sends prompts to a model.

On Linux or macOS, run `bun run build` and then `KIRO_BENCH_SESSIONS=1000 cargo test --workspace --release -- --nocapture`. The number selects how many fictional sessions to create. Without that variable, the mixed-history test uses ten sessions and emits no timings. The reported microseconds exclude fixture creation. Set `KIRO_BENCH_WORKERS` to compare worker counts in the test process. The desktop uses at most eight bulk workers and leaves one logical CPU available when possible. Index readers return their slots between files, including when paused. The original four-worker measurements below describe the earlier implementation.

With `KIRO_BENCH_SESSIONS` set, the test also restores cached measurements in a fresh watcher, discards the synthetic database’s message lookup, and invalidates its checkpoints. The `legacy_index_upgrade` phase must retain the message count. The two append scenarios distinguish an inventory scan from an update for a known file. The latter measures handling the changed path and updating search. It excludes OS event delivery, the frontend debounce, and painting. Use the separate Linux notification test for actual filesystem delivery.

```bash
KIRO_BENCH_SESSIONS=100000 cargo test --workspace --release mixed_history -- --nocapture
KIRO_BENCH_MESSAGES=1000000 cargo test --workspace --release replacement_reads_only
```

The second test creates an in-memory FTS5 database and backfills the lookup. Deleting ten messages must take fewer than 1,000 SQLite VM instructions regardless of how many unrelated sessions exist. A separate interrupted-upgrade test checks retained archived messages, the resumed cursor, and zero writes on repeat migration.

For a separate browser exercise, run `bun frontend.ts fixture` and open `http://localhost:5174/`. The fixture supplies fictional desktop responses, including a 1,000-message conversation, a tool result, and a subagent. The browser's Performance panel shows a `Dashboard ready` measurement. Expand the example workspace, open the conversation, and inspect the mounted `article` elements while scrolling. The fixture has its own HTML entry point and stays out of the app bundle.

In the fixture, select one sidebar directory before merging both paths in Manage Projects. Verify that the group is partially checked and that only one session remains in scope. Clear the management query and selection, undo the merge, and confirm that the same directory remains checked. Inspect the titlebar progress menu and then the separate refresh button. Only the button should add an `index-request` performance mark. In Sessions, choose Prompts only and find `Review complete` with hidden and nested content enabled. The child result should appear without changing the checkboxes.

Measure the same workload before and after each change, with a release build for comparisons and a development build for debugging. Keep session content, paths, and identifiers out of performance output.

| Workload | What to measure |
| --- | --- |
| 100, 1,000, 10,000, and 100,000 sessions across IDE, legacy CLI, and unified storage | Cold and warm sidebar and dashboard latency, discovery time, and peak resident memory |
| One long transcript, large tool results, workflows, and subagents | Selection to first visible message, scroll and resize performance, and memory |
| An unchanged tree, then 1–10 changed sessions | Files and bytes read, cache hits and misses, incremental refresh time, and writes |
| Full rebuild with concurrent searches | Index throughput, time to first results, search latency, and writer contention |
| Local day, week, and month summaries | Time to filter, parse, and aggregate, excluding model execution |

Compare 1, 2, 4, and 8 workers where available. Use repeated runs to report the median and 95th percentile, record the build and filesystem, and distinguish a new process from a cold filesystem cache. Inspect CPU, worker waits, lock contention, and frontend long tasks alongside elapsed time. Measure the desktop in the native WebView, including WSLg where applicable. A browser preview cannot exercise native session access.

The initial targets are 50% less time to a usable cold sidebar, 70% less on warm startup, 2–4× faster dashboard and local statistics, and 2–5× faster full indexing on large histories. Treat these as goals to evaluate against the baseline. Check small histories for overhead. An unchanged refresh should skip trace parsing, and appended files should cost roughly the size of their new data.

## Implementation sequence

1. **Keep the desktop responsive.** Move filesystem and SQLite work in Tauri commands onto blocking workers. Keep synchronous readers usable by the CLI and MCP server. Only the latest selection, workspace, dashboard filter, or search may update its view, including errors and loading indicators. Render the sidebar, dashboard, and search independently.
2. **Bound parallel work.** Share a per-process budget for discovery, parsing, indexing, and statistics. Scale down on small machines and cap bulk reads at eight workers. Leave capacity for interactive work. Bound intermediate results, join workers, and handle failed operations without stranding waiters. Keep nested batches from multiplying concurrency.
3. **Share discovery.** In `backend/sessions`, publish immutable snapshots indexed by session ID and workspace. Coalesce simultaneous loads, keep filesystem work outside global locks, and retain the 30-second automatic refresh interval. Refresh explicitly on user request. Separate headers from usage extraction so standalone transcripts do not delay browsing. Resolve workflow membership and credit fallbacks once, including untagged steps and runs without a directory.
4. **Pipeline search indexing.** In `backend/search`, identify changes before parsing. Read from the last complete JSONL offset, leave partial lines pending, and replace changed IDE records and truncated or replaced traces. Extract text concurrently. Use one index writer, bounded transactions, and per-session rollback for messages, metadata, and offsets. Reconcile archives after discovery and processing. Keep WAL readers available, preserve ranking and filters, and distinguish incremental refresh from a full rebuild.
5. **Parallelize dashboard inputs.** Filter by source and path before loading details. Read IDE headers and uncached execution summaries concurrently. Limit cache reads to relevant files where possible, and batch changes. Aggregate in input order to preserve credit arithmetic, daily attribution, and source totals.
6. **Parallelize local analysis.** Select sessions by activity before loading transcripts. Summarize each independently, drop large payloads promptly, and merge in order. Share this path across desktop analysis, CLI statistics, and MCP. Stream trace events in order, match late charges and tool results, and avoid constructing display-only blocks for statistics. Keep report writes ordered.
7. **Limit rendering work.** Precompute workspace activity and workflow lookups, memoize expensive derived data, and limit the number of rendered transcript rows. Preserve variable heights, scroll position, action expansion, selection, copying, and independent subagent panes. Profile expanded workspace lists before adding windowing there.
8. **Reuse derived summaries across launches.** If cold measurements show repeated trace parsing, store versioned usage summaries in the existing local database. Validate file identity, length, modification time, and complete record boundaries. Recompute on stale or malformed data and fall back to file reads when the cache is unavailable. Store only derived usage and freshness information. Share extraction when consumers need the same records and can use identical record boundaries.

## Verification

Compare single-worker and parallel results on the same files. Include duplicate IDs, missing and malformed records, late usage, untagged workflow steps, incomplete lines followed by appends, truncation, replacement, and deletion. Exercise concurrent discovery, loader failure and retry, database rollback, searching during refresh, and superseded requests. Check exact credit totals, transcript order, archive retention, and the privacy of CLI and MCP responses.

Run `just fmt`, `bun run build`, `cargo test --workspace`, `just test-all`, `bun lint`, `bun test`, `just ci`, and `bun run tauri build --debug --no-bundle`. Record performance results separately from correctness checks.

## Reference measurements

These release-mode measurements used fictional sessions on Linux with temporary storage on `tmpfs`. Each sample started a fresh process, created the files, and ran the operations in the order below. The OS could cache those files. The baseline used the original readers and the same workload. The comparison used four workers and included dependency updates. Times exclude file creation, desktop rendering, and Kiro CLI execution.

For 1,000 sessions, each column summarizes 20 runs in milliseconds. The 95th percentile is the 19th value in ascending order.

| Operation | Baseline median | Parallel median | Baseline p95 | Parallel p95 |
| --- | ---: | ---: | ---: | ---: |
| First sidebar | 18.94 | 5.52 | 23.31 | 8.95 |
| Repeat sidebar | 1.50 | 0.13 | 2.96 | 0.31 |
| First dashboard | 4.41 | 6.29 | 8.04 | 11.16 |
| Repeat dashboard | 3.23 | 1.13 | 5.89 | 2.33 |
| Open the long transcript | 4.26 | 1.28 | 7.06 | 2.34 |
| Rebuild the search index | 202.64 | 79.66 | 268.47 | 107.50 |
| Refresh unchanged files | 15.22 | 7.46 | 20.43 | 17.60 |
| Refresh after one append | 13.88 | 7.21 | 23.30 | 9.39 |
| Search for the new message | 0.63 | 0.70 | 0.96 | 0.81 |
| Compute the local weekly overview | 313.09 | 4.54 | 414.31 | 5.30 |

Deferring usage extraction makes the sidebar available sooner and shifts some cost to the first dashboard request. At 100 sessions, the median first dashboard took 2.63 ms, up from 1.63 ms over five runs. At 10,000 sessions, it took 25.59 ms, down from 37.85 ms over three runs. Search latency varied around a millisecond. The largest savings in local analysis come from resolving each session against one shared catalog.

For 10,000 sessions, the median time to rebuild the index fell from 4.59 s to 0.84 s. Median peak resident memory for the benchmark process fell from 25.1 MiB to 19.9 MiB. The rebuild parsed 9,000 CLI traces. Refreshing unchanged files parsed zero traces, and appending a 49-byte record parsed exactly those 49 bytes. Refresh still checks file metadata and validates the indexed prefix with bounded reads. The byte counter measures complete JSONL records passed to the parser, excluding those checks.
