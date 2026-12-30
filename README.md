<h1 align="center">
  <img src="assets/spicy.png" width="64" alt=""><br>
  Spicy
</h1>

<p align="center">
  Find large files and folders on an interactive 3D map of your drive.<br>
  Spicy runs on Windows without installation.
</p>

<p align="center">
  <a href="https://github.com/vrazraz/Spicy/releases/latest/download/Spicy.exe"><img src="docs/images/download.svg" width="308" alt="Download the latest Spicy.exe for Windows x64"></a>
</p>

<p align="center">
  <a href="https://github.com/vrazraz/Spicy/releases/latest">Release notes</a> &nbsp;·&nbsp;
  <a href="https://github.com/vrazraz/Spicy/releases/latest/download/Spicy.exe.sha256">SHA-256</a> &nbsp;·&nbsp;
  <a href="README.ru.md">По-русски</a>
</p>

<p align="center">
  <a href="docs/images/spicy-light.png"><img src="docs/images/spicy-light.png" width="49%" alt="Light theme. The Studio folder uses 82.4 MB across nine top-level folders."></a>
  <a href="docs/images/spicy-dark.png"><img src="docs/images/spicy-dark.png" width="49%" alt="Dark theme. Hovering over Textures shows 7.67 MB, or 9.3% of Studio."></a>
</p>

<p align="center"><em>The Studio folder in light and dark mode. Click either screenshot to enlarge it.</em></p>

## Find what's taking up space

1. **Open [Spicy.exe](https://github.com/vrazraz/Spicy/releases/latest/download/Spicy.exe).** Pick a drive on the opening chart, click the folder icon or drop a folder onto the window.
2. **Follow the widest sectors.** Each ring takes you one level deeper. Files and subfolders share their parent’s color. Hover to see the name, size and share of the total. Click a folder to explore it.
3. **Inspect a file before removing it.** Right-click a file or folder to open it in Explorer, copy its path or move it to the Recycle Bin. Spicy updates the chart without rescanning the drive.

In the example above, the purple **Textures** folder takes up **9.3%** of **Studio**. The sector expands on hover, but the percentage always reflects the original size.

## Controls

| Action | How |
| --- | --- |
| Rotate or tilt the chart | Drag sideways to rotate or up and down to tilt. |
| Go up a level | Click **Back** or a folder in the path at the top. |
| Search by name | Press <kbd>Ctrl</kbd> + <kbd>F</kbd> and type part of a file or folder name. |
| Open the command menu | Press <kbd>Space</kbd> or click the center of the results chart. |
| Choose another drive | Click **Home**. Press <kbd>Esc</kbd> before a new scan to restore the last results. |
| Refresh or rescan | Click **Refresh**. Hold <kbd>Shift</kbd> while clicking to force a full scan. |
| Change theme or language | Use the bottom-right controls for light, dark or system theme and English or Russian. |

## AI assistance

Click **✦** in the upper right. If Spicy finds Codex, Claude Code or Grok and you’re already signed in, select it and click **Connect**. You can also start Ollama or LM Studio with a chat model, or enter a base URL, model and API key for an OpenAI Chat Completions compatible server.

- **What is this?** in the right-click menu opens a callout explaining what a file or folder might contain, which application uses it and how removal could affect you. Keep rotating the chart, exploring folders or asking about other segments while you wait. Up to three questions run at once. **Stop** cancels just that request. A cloud provider may still charge for a request it has received.
- Each callout stays open until you click **×**. Use the chevron to collapse it. If you navigate away, the line reconnects when its segment reappears. Asking about the same item again brings the existing answer into view.
- **The broom** reviews files and folders on every ring of the current chart. Check the request count before you start. Possible caches and temporary files appear in green. Hover for the reason. The total counts nested items once and excludes free space and **Other**.

**Privacy and cost.** Connecting sends a test request. Analysis shares names, partial paths, sizes and counts. Folder explanations include up to eight child names. Spicy excludes file contents. Installed agents may use paid cloud services. Spicy keeps your API key in memory until you disconnect or close the app.

AI can make mistakes. Check each suggestion before removing anything. The agent never deletes files.

## Scanning and file sizes

Spicy can scan folders without administrator rights. For a whole NTFS drive, choose **Run as administrator**, approve the Windows prompt and select the drive. Spicy can then read the Master File Table (MFT) directly in read-only mode. If direct access is unavailable, it walks the folders instead. The status bar shows the method and elapsed time.

<details>
<summary><strong>How to read the chart</strong></summary>

- Each chart shows up to 10 rings. Select a folder to see deeper levels. The drive root includes a separate sector for free space reported by Windows.
- The chart groups small entries under **Other**. Files smaller than 4 KiB count toward folder totals without a separate entry. Search runs in the background over stored names and returns up to 500 matches.
- Spicy counts the logical length of the unnamed data stream at each path, including every hard link. Compression, sparse files, hard links and system data can make the total differ from physical disk usage.
- The scanner skips reparse points, DOS aliases and NTFS metadata. Inaccessible directories contribute zero bytes. Files may change during a live scan.

</details>

<details>
<summary><strong>Fast refresh and scan verification</strong></summary>

For direct NTFS scans, Spicy overlaps reads with parallel record decoding. Folder scans use parallel Win32 directory enumeration. Hover over the scan method in the status bar to see why a drive scan fell back to folder enumeration.

**Refresh** can reuse decoded MFT records for the current drive. If the NTFS change journal is available, Spicy rereads the affected groups of records and rebuilds the tree. Otherwise it can reuse records while Windows reports no changes under the drive root. Closing Spicy clears the cache.

**Verify MFT** runs both scanners. If their logical totals differ by more than 1%, Spicy uses the folder scan. Verification temporarily stores both trees and adds a complete folder scan. Leave it off for speed measurements.

</details>

<details>
<summary><strong>Verify a download</strong></summary>

Windows may warn you because the executable is unsigned. Download `Spicy.exe.sha256` from the [same release](https://github.com/vrazraz/Spicy/releases/latest) as the executable. In the download folder, run this in PowerShell and compare the hash with the one in the checksum file.

```powershell
Get-FileHash .\Spicy.exe -Algorithm SHA256
```

</details>

## Build from source

With Rust and the MSVC x64 toolchain installed, run these commands in PowerShell from the repository root.

```powershell
./scripts/build.ps1
./dist/Spicy.exe
```

The script also writes `dist/Spicy.exe.sha256`. To build directly with Cargo on Windows x64, run `cargo build --locked --release` and open `target/release/spicy.exe`.

<details>
<summary><strong>Tests, profiling and releases</strong></summary>

```powershell
cargo test --locked --features bench
```

The suite covers directory scans, NTFS records and fragmented layouts, malformed input, cancellation, search, deletion and headless UI frames.

For optional heap profiling, build with the `dhat-profile` feature and open the resulting `dhat-heap.json` in [dhat viewer](https://nnethercote.github.io/dh_view/dh_view.html).

```powershell
cargo build --release --features dhat-profile
./target/release/spicy.exe
```

See [benchmarking and PGO](docs/performance.md) for the CLI, the image test and repeatable memory and timing comparisons.

To publish a release, set the next stable package version in `Cargo.toml`. Run `cargo check` to refresh `Cargo.lock`, then commit both files and push to `main`. The [release workflow](.github/workflows/release.yml) tests and builds the Windows x64 app, creates the matching tag and publishes `Spicy.exe` and its SHA-256 checksum. Published versions are skipped.

</details>

<details>
<summary><strong>Project layout and rendering</strong></summary>

Spicy uses Rust, `egui` and `glow`. A shared mesh stores the projected faces and the shadow. Picking tests the same triangles in reverse draw order. The hover outline animates independently of the cached geometry.

Both scanners build the same flat tree with interned names and 12-byte file records. The tree and the MFT refresh cache share file names.

```
src/
├── main.rs            # entry point, mimalloc allocator, dhat gate
├── ai/                # agent discovery, connections and metadata analysis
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
    ├── app/assistant.rs # agent settings, explanations and review results
    ├── app/toolbar.rs # navigation, breadcrumbs, preferences and tooltips
    ├── dial/          # drive picker, projected geometry and animation
    └── sunburst.rs    # mesh-baked sunburst with hit-testing
```

</details>

## Roadmap

- Settings persistence (theme, last scan, window size).
- Code-signing for SmartScreen (see [docs/signing.md](docs/signing.md)).

## License

[MIT](LICENSE).
