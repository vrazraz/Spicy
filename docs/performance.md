# Measuring Spicy on Windows

## Choosing the scanner

Use the MSVC x64 Rust toolchain. The optional `bench` feature builds a console
executable that accepts `--bench MODE PATH ITERATIONS [NEW_CSV]`. The desktop
build still works independently. To keep the two binaries side by side, run
these commands in PowerShell from the repository root.

```powershell
cargo build --locked --release --features bench
Copy-Item -LiteralPath .\target\release\spicy.exe -Destination .\target\spicy-bench.exe
cargo build --locked --release
.\target\spicy-bench.exe --bench walk .\src 7
```

| Mode | Input and behavior |
| --- | --- |
| `walk` | Enumerate a folder or whole drive with Win32. |
| `auto` | Try MFT on a drive root and fall back to enumeration. |
| `mft` | Require direct access. Exit with an error if unavailable. |
| `compare` | Run a full MFT scan and a walk per iteration, alternating which goes first. |
| `refresh` | Start with a full MFT scan, then refresh the same drive in one session. |
| `refresh-check` | Flush the first CSV row to change the report's size. Compare the last refresh against an independent full MFT scan. Use at least three iterations and a new CSV on the scanned drive. |
| `verify` | Compare MFT with a second directory scan. Return the directory tree if totals differ by over 1%. |
| `image` | Read a raw NTFS volume image starting at its boot sector. No mounting or elevation required. |

For direct access, use an elevated PowerShell window. Choose a local NTFS
drive. The optional final argument creates a new report and refuses to
overwrite a file.

```powershell
.\target\spicy-bench.exe --bench mft E:\ 7 .\target\mft-results.csv
.\target\spicy-bench.exe --bench compare E:\ 3 .\target\comparison.csv
.\target\spicy-bench.exe --bench refresh E:\ 6 .\target\refresh.csv
.\target\spicy-bench.exe --bench refresh-check E:\ 5 .\target\refresh-check.csv
.\target\spicy-bench.exe --bench walk E:\ 3
.\target\spicy-bench.exe --bench verify E:\ 1
```

The CSV reports the backend, file and folder counts, logical bytes, and
three independent durations in milliseconds. `scan_ms` includes input,
decoding, sorting and tree construction. `search_ms` measures a search for
a deliberately unlikely substring. `layout_ms` measures root layout and
mesh generation. Startup, window presentation and GPU time are excluded.
Use the console to see any fallback reason printed on stderr.

For a WizTree comparison, scan the same drive with the same elevation,
alternate the order of the two programs, record first runs separately and
compare medians over multiple warm runs. Check counts and hard-link settings.
Do not use verification times or timings of cached images as whole-drive
results. Do not assume equal results on a volume that is changing.

## Comparing memory and time

The Windows driver samples [process memory counters](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex)
after each scan, while the completed tree and any refresh cache are live,
before search and layout. The CSV uses bytes. `working_set_bytes` measures
resident pages and `private_bytes` measures private committed memory.
Their `peak_` columns cover the process lifetime through that sample.
These counters include allocator overhead and exclude the desktop window.

Save the instrumented baseline as `target/spicy-memory-before.exe` and
the candidate as `target/spicy-bench.exe`. The comparison script starts
a fresh process per build and pair, alternates order and writes the CSV
only after the last run. Use an elevated shell for a drive root.

```powershell
.\scripts\compare-memory.ps1 -ScanPath E:\ -Mode refresh -Pairs 4 -Scans 7 -Report .\target\memory.csv
```

Each build completed four full scans and 24 USN refreshes on a volume
with about 1.21 million files and 227,000 folders. All 56 results agreed
exactly on file count, folder count and logical bytes. The table shows
medians. Each session contributes one peak
from the last row. Refresh medians use all 24 samples per build.

| Metric | Original cache | Shared names and compact links |
| --- | ---: | ---: |
| Working set after full scan | 214.4 MiB | 121.3 MiB |
| Peak working set per session | 240.8 MiB | 132.9 MiB |
| Peak private commit per session | 310.7 MiB | 200.1 MiB |
| Full MFT scan | 6,922 ms | 6,913 ms |
| USN refresh | 135.6 ms | 88.3 ms |

The drive was live. A short folder benchmark ran during part of this
comparison, so the 9 ms difference in full scan times is within the
variation between runs. The improvement is concentrated in sessions
using the MFT cache. An independent Win32 walk of the Rust
documentation (49,466 files, 100
scans per build) took 29.93 ms versus 29.66 ms. Median session peaks
were 31.9 and 33.0 MiB, respectively. This small-folder test showed
no memory savings.

## Refresh behavior

The desktop app retains one drive's decoded records in memory, with a
192 MiB budget for batch data. A fresh process or **Shift + Refresh** starts
a new full scan. **Verify MFT** also bypasses the cache. No file index is
written to disk. The original tree and cache share a frozen UTF-8 name
table with four bytes per string boundary. Ordinary cached links use
20 bytes each on x64. Changed groups keep their decoded text separately,
so a refresh can add names without copying the original table. Dropping
the session releases its reference to the original names.

The `usn` backend reads the existing [NTFS change journal](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_read_usn_journal)
from a position captured before the full scan. It rereads groups of 256
records that contain changed file references, then rebuilds the tree from
all groups. Spicy never creates or modifies the journal. If the journal
is unavailable, the `unchanged` backend requires a continuously quiet
[subtree notification handle](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-findfirstchangenotificationw).
The `mft` label always means a full pass. A changed volume identity, a
discontinuity in the journal, too many changes or a changed group with
split records triggers a full pass.

Windows can [combine writes to open files](https://learn.microsoft.com/en-us/windows/win32/fileio/change-journal-records).
Allow active writes to finish before checking totals. Use **Shift + Refresh**
for a fresh read if a file was already open during the initial scan.
Measure the first scan and subsequent updates separately. For
`refresh-check`, compare the logical byte count before and after the
report grows. Other programs writing to the drive can affect this test.

### Earlier change-detection test on a 1 TB NTFS SSD

The elevated release driver measured a single session with about 1.21
million files and 227,000 folders. The only deliberate change was the first
124 bytes written to the new summary CSV. These are scan timings only.

| Pass | Time | Change in logical bytes since initial scan |
| --- | ---: | ---: |
| Initial MFT read | 6,825.198 ms | 0 |
| First refresh after the CSV grew | 132.919 ms | +124 |
| Five USN refreshes, median | 133.366 ms | +124 |
| Independent full MFT read | 6,713.367 ms | +124 |

The last full pass took 50.3 times as long as the median refresh. All
five updates matched the final full pass in file count, directory count
and logical bytes. This measures a small change in an existing session.
The ratio does not describe startup, a busy volume or WizTree.

In a separate comparison of three pairs with the same elevation, the
median full MFT time was 6,989 ms and the median walk time was 7,734 ms.
MFT counted 10 more files and 10 more folders, a difference of
109,336,688 logical bytes (0.0114% of the walk total). The comparison
records aggregate data only, so it cannot identify those entries.

## Validating the decoder

The fixture tests include fragmented and multi-record MFT data, short
names, multiple links, reparse subtrees, resident and nonresident data,
a multi-buffer scan and damaged records. An additional test uses the
`testfs1` image distributed in the [ntfs 0.4.0 crate](https://crates.io/crates/ntfs/0.4.0).
Its creation script specifies four files totaling 501,010 bytes and 513
subdirectories. The crate is only a source for the test fixture.

```powershell
cargo info ntfs@0.4.0
$env:SPICY_TEST_IMAGE = (Get-Item "$env:USERPROFILE\.cargo\registry\src\*\ntfs-0.4.0\testdata\testfs1").FullName
cargo test --locked --features bench -- --include-ignored
.\target\spicy-bench.exe --bench image $env:SPICY_TEST_IMAGE 7
```

The drive reader gets [NTFS volume geometry](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ns-winioctl-ntfs_volume_data_buffer)
and follows the unnamed data runs of record zero. It validates
[update sequence arrays](https://learn.microsoft.com/en-us/windows/win32/devnotes/multi-sector-header)
before reading attributes. File lengths come from the resident value length
or the logical size of the initial nonresident data extent. The scanner
opens the volume read-only, without a lock or a snapshot.
The MFT allocation bitmap can identify large runs of unused records.
Spicy checks gaps with [FSCTL_GET_NTFS_FILE_RECORD](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_get_ntfs_file_record)
and retries without skipping on a discrepancy. For an accessible split
file whose length is unresolved, [OpenFileById](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-openfilebyid)
allows a metadata lookup on the same live volume. Image scans never query
host files.

## Optional profile-guided optimization

Use PowerShell 7 and provide stable, representative workloads. Substitute
your own folders. An optional raw volume image lets training exercise the
MFT decoder without admin access.

```powershell
rustup component add llvm-tools-preview
.\scripts\pgo.ps1 -TrainingPaths @('.\src', '.\docs') -Image $env:SPICY_TEST_IMAGE -Runs 7
```

The script applies [Rust PGO](https://doc.rust-lang.org/rustc/profile-guided-optimization.html)
to the application crate, merges the profiles and alternates baseline and
optimized runs in fresh processes. Each run directory under `target/pgo`
contains aggregate CSVs, both benchmark executables, the merged profile and
the optimized desktop executable. The sample index follows the supplied
path order, with the optional image last. Compare equivalent scans only.
Training timings include instrumentation overhead. Run
`cargo build --locked --release` to restore an ordinary desktop build.
