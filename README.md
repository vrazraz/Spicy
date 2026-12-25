# Spaci

**Interactive sunburst visualizer for Windows disk space.** Written in Rust
with `egui` + `glow`. Single portable `.exe` (~4 MB), zero install.

Scan a drive or folder and see exactly what's eating your space — every segment
is clickable, zoomable, and removable.

## Highlights

- **Sunburst diagram** up to 10 nested rings, progressively thinning by 5% per
  level. Auto-colored via path hashing, free disk space rendered as a separate
  segment at root level.
- **Whole NTFS drives** use a read-only MFT scanner when the volume is
  accessible. Two reusable buffers overlap reads with parallel record decoding.
- **Folders and other drives** use parallel `FindFirstFileExW` enumeration.
  Both scanners build the same flat tree with interned names and 12-byte file
  records. Files below 4 KiB contribute to totals but have no individual entry.
- **Search (Ctrl+F)** runs in the background over the stored names, cancels
  outdated queries and shows up to 500 results.
- **Filters** by file category (video / audio / image / document / code /
  archive / executable / other) and minimum size. Non-matching files dim
  instead of disappearing.
- **Context menu** (right click): open in Explorer, copy path, move to Recycle
  Bin (incremental tree update — no full rescan).
- **Drag & drop** any folder onto the window to scan it.
- **Themes**: light / dark / system.
- **i18n**: Russian and English (auto-detected).

## Build

```bash
cargo build --release
```

Binary: `target/release/spaci.exe`.

Optional heap profiling:

```bash
cargo build --release --features dhat-profile
./target/release/spaci.exe   # writes dhat-heap.json on exit
```

Open the output in [dhat viewer](https://nnethercote.github.io/dh_view/dh_view.html).

## Run

Just double-click `spaci.exe`. No installation. No registry writes. Configuration
is ephemeral (session-only for now; persistence is on the roadmap).

### Scanning a drive

Use **MFT · Run as admin** to restart via Windows UAC, then select a drive.
If you decline the prompt the existing window stays open. No elevation is
requested automatically. Folders always use the normal scanner. If direct
access fails, the drive scan switches to folder enumeration. The status bar
shows the actual backend and elapsed time. Hover over the backend to see
the fallback reason. Inaccessible directories contribute zero bytes.

**Refresh** can reuse decoded MFT records for the current drive in memory.
The tree and refresh cache share file names. The cache keeps a compact
record for each ordinary link and rereads changed groups on demand.
With an existing NTFS change journal, Spaci rereads the affected groups of
records and rebuilds the tree. Without a journal, it can reuse the records
while Windows reports no changes under the drive root. Hold **Shift** when
clicking **Refresh** to force a full scan. Closing Spaci discards the cache.

The optional **Verify MFT** checkbox runs both scans. It uses the directory
result if the logical totals differ by more than 1%. This costs an additional
full walk and temporarily holds two trees. Leave it off for speed measurements.

Spaci counts the logical length of the unnamed data stream at each path,
including each hard link. It skips reparse points, DOS aliases and NTFS
metadata. Physical allocation can differ due to compression, sparse files,
hard links and system data. Free space comes from Windows. Scans are live,
so results can change while other programs write files.

See [benchmarking and PGO](docs/performance.md) for the CLI, the image test
and a repeatable way to compare memory use and scan times.

## Tests

```bash
cargo test --locked --features bench
```

The suite covers directory scans, NTFS records and fragmented layouts,
malformed input, cancellation, search, deletion and headless UI frames.

## Project layout

```
src/
├── main.rs            # entry point, mimalloc allocator, dhat gate
├── bench.rs           # optional console timing driver
├── disks.rs           # Windows fixed-drive enumeration
├── i18n.rs            # RU/EN strings, size & count formatters
├── ops/file_ops.rs    # open-in-Explorer, move-to-trash
├── scan/
│   ├── builder.rs     # shared flat storage and bottom-up totals
│   ├── mft/           # volume access, run lists and FILE records
│   ├── names.rs       # string interner (NameArena)
│   ├── search.rs      # cancellable search
│   ├── tree.rs        # FsTree / FlatDir / FlatFile / NodePath
│   └── walker.rs      # parallel directory enumeration
├── theme.rs           # palette and theme mode
└── ui/
    ├── app.rs         # SpaciApp (toolbar, panels, state)
    └── sunburst.rs    # mesh-baked sunburst with hit-testing
```

## Roadmap

See [prd.md](prd.md) for the full spec. Major items still pending:

- Settings persistence (theme, last scan, window size).
- Code-signing for SmartScreen (see [docs/signing.md](docs/signing.md)).
- Module split of `app.rs` into `toolbar`, `breadcrumbs`, `disks_panel`, etc.

## License

[MIT](LICENSE).
