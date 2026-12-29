# Spicy 3D

This branch contains the **Windows x64 3D preview**. Build it with
`./scripts/build-3d.ps1` in PowerShell, then open `dist/Spicy-3D.exe`.
The [published flat version](https://github.com/vrazraz/Spicy/releases/latest/download/Spicy.exe)
can run alongside it.

**Interactive sunburst visualizer for Windows disk space.** Written in Rust
with `egui` + `glow`. Single portable `.exe` (~4 MB), zero install.

Scan a drive or folder and see exactly what's eating your space — every segment
is clickable, zoomable, and removable.

## Highlights

- **3D sunburst diagram** with up to 10 rings. Descendants inherit their
  parent folder's hue. Free disk space has a separate sector at the root.
- **Whole NTFS drives** use a read-only MFT scanner when the volume is
  accessible. Two reusable buffers overlap reads with parallel record decoding.
- **Folders and other drives** use parallel `FindFirstFileExW` enumeration.
  Both scanners build the same flat tree with interned names and 12-byte file
  records. Files below 4 KiB contribute to totals but have no individual entry.
- **Search (Ctrl+F)** runs in the background over the stored names, cancels
  outdated queries and shows up to 500 results.
- **Context menu** (right click): open in Explorer, copy path, move to Recycle
  Bin (incremental tree update — no full rescan).
- **Drag & drop** any folder onto the window to scan it.
- **Themes**: light / dark / system.
- **i18n**: Russian and English (auto-detected).

## Drive picker and chart

Drag horizontally to rotate either chart and vertically to adjust its tilt
between 22° and 48°. A drag never opens a folder. Click a sector to explore it.
Hover lifts the sector, expands it into available space and animates a
highlight in colours matched to the sector around its upper edge.

Spicy opens with one sector per available fixed drive. Each sector shows
the drive letter and, when space permits, the percentage used. Hover for
capacity details. Click a sector to scan that drive, or use the folder
icon at the top right to scan a directory. The rotating ring shows scan progress.

In the results, hover to expand a sector. The center shows the item's
name, size and original percentage of the chart. Move away to restore
the original proportions. Click the home icon to choose another disk.
Press **Esc** before starting another scan to restore the last results.

Home and Back sit to the left of the breadcrumb path. Refresh, Open folder
and Search stay at the right edge while long paths scroll horizontally.
The theme and language buttons sit beside the administrator control.
Hover over an icon for its description and shortcut.
Press **Space** or click the center of the results chart to open the
command menu. Move past the main ring to reveal additional actions.
Click to select a command or press **Esc** to cancel.

## Build

```powershell
./scripts/build-3d.ps1
```

The build uses the MSVC x64 target and copies the result to
`dist/Spicy-3D.exe`, leaving `target/release/spicy.exe` intact.

Optional heap profiling:

```bash
cargo build --release --target x86_64-pc-windows-msvc --features dhat-profile
./target/x86_64-pc-windows-msvc/release/spicy.exe   # writes dhat-heap.json on exit
```

Open the output in [dhat viewer](https://nnethercote.github.io/dh_view/dh_view.html).

## Run

Double-click `dist/Spicy-3D.exe`. Windows may show a warning because the
executable is unsigned. After the build, the EXE runs without installation.

### Scanning a drive

Use the floating **Run as administrator** button in the lower-right corner
to restart via Windows UAC, then select a drive.
If you decline the prompt the existing window stays open. No elevation is
requested automatically. Folders always use the normal scanner. If direct
access fails, the drive scan switches to folder enumeration. The status bar
shows the actual backend and elapsed time. Hover over the backend to see
the fallback reason. Inaccessible directories contribute zero bytes.

**Refresh** can reuse decoded MFT records for the current drive in memory.
The tree and refresh cache share file names. The cache keeps a compact
record for each ordinary link and rereads changed groups on demand.
With an existing NTFS change journal, Spicy rereads the affected groups of
records and rebuilds the tree. Without a journal, it can reuse the records
while Windows reports no changes under the drive root. Hold **Shift** when
clicking **Refresh** to force a full scan. Closing Spicy discards the cache.

The optional **Verify MFT** checkbox runs both scans. It uses the directory
result if the logical totals differ by more than 1%. This costs an additional
full walk and temporarily holds two trees. Leave it off for speed measurements.

Spicy counts the logical length of the unnamed data stream at each path,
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

## Rendering

The disk uses the existing egui renderer. A shared mesh stores the projected
faces and the shadow. Picking tests the same triangles in reverse draw order.
The hover outline animates independently of the cached geometry. The scanner,
tree storage and MFT cache are shared with the flat version.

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
    ├── app.rs         # SpicyApp (panels and state)
    ├── app/toolbar.rs # navigation, breadcrumbs, preferences and tooltips
    └── sunburst.rs    # mesh-baked sunburst with hit-testing
```

## Roadmap

- Settings persistence (theme, last scan, window size).
- Code-signing for SmartScreen (see [docs/signing.md](docs/signing.md)).

## License

[MIT](LICENSE).
