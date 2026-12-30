<div align="center">

<img src="src-tauri/icons/128x128.png" width="120" height="120" alt="iPhone Backup Sync Logo" />

# iPhone Backup Sync

<p>
  <a href="https://github.com/mahdis24/iphone-backup-sync/releases/latest"><img src="https://img.shields.io/github/v/release/mahdis24/iphone-backup-sync?color=0891B2&label=Release&logo=github" alt="GitHub Release" /></a>
  <a href="https://github.com/mahdis24/iphone-backup-sync/actions/workflows/ci.yml"><img src="https://github.com/mahdis24/iphone-backup-sync/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <a href="https://microsoft.com/windows"><img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D4?logo=windows&logoColor=white" alt="Platform" /></a>
  <br />
  <a href="https://tauri.app/"><img src="https://img.shields.io/badge/Tauri-v2-0891B2?logo=tauri&logoColor=white" alt="Tauri v2" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024%20Edition-B7410E?logo=rust&logoColor=white" alt="Rust" /></a>
  <a href="https://vuejs.org/"><img src="https://img.shields.io/badge/Vue-3.5-4FC08D?logo=vue.js&logoColor=white" alt="Vue 3" /></a>
  <a href="https://www.typescriptlang.org/"><img src="https://img.shields.io/badge/TypeScript-6.x-3178C6?logo=typescript&logoColor=white" alt="TypeScript" /></a>
</p>

<a href="https://mahdis24.tech/iphone-backup-sync/"><img src="https://img.shields.io/badge/Website-mahdis24.tech%2Fiphone--backup--sync-0891B2?logo=googlechrome&logoColor=white" alt="Official Website" /></a>

<a href="https://github.com/mahdis24/iphone-backup-sync/releases/latest"><img src="https://img.shields.io/badge/Download-Latest%20Release%20(.exe)-2EA44F?logo=github&logoColor=white" alt="Download Latest Release" /></a>

</div>

---

**iPhone Backup Sync** is a high-performance desktop application designed for fast, incremental local backup of iPhone DCIM photos and videos to Windows drives using Rust, Tauri, and `libimobiledevice` / Windows Portable Devices (WPD) protocols. Communicating directly with low-level device streaming interfaces, it prevents MTP transfer freezes, handles size conflicts without overwriting, and operates completely offline with zero cloud subscriptions.

---

## Comparison

| Feature / Capability                      | `iphone-backup-sync`                                                                                              | Windows File Explorer                                                                                     | iTunes / iCloud for Windows                                                                         |
| :---------------------------------------- | :---------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------- |
| **Incremental Sync**                      | **Yes** - indexes destination and copies only new or modified assets                                              | **No** - manual drag-and-drop; re-evaluates all files on every copy                                       | **Partial** - iTunes creates opaque device image; iCloud syncs through cloud                        |
| **Conflict & Duplicate Handling**         | **Non-destructive** - preserves originals, saves size mismatches as `<stem>_new.<ext>`, skips verified duplicates | **Destructive / Guesswork** - prompts to overwrite or skip without byte verification                      | **Opaque** - overwrites or replaces local files based on cloud cache state                          |
| **Scan Transparency**                     | **High** - multi-stage real-time progress with live counters for enumeration, backup indexing, and diffing        | **None** - opaque green loading bar without file counts or phase indicators                               | **None** - indeterminate spinning indicator                                                         |
| **Connection Stability & Crash Recovery** | **High** - atomic `.part` streaming, strict byte verification, resumable scan checkpoints, drive keep-alive, and clean disconnect pause/resume | **Poor** - freezes with _"Catastrophic failure"_ or _"Device unreachable"_, leaving corrupt partial files | **Moderate / Rigid** - fails entire backup batch if a single connection timeout occurs              |
| **Cancellation & Stop**                   | **Safe & Instant** - dedicated Cancel Scan and Stop Sync buttons; automatically removes partial `.part` fragments | **Unresponsive** - canceling often hangs Explorer or leaves corrupt truncated files                       | **Slow / Incomplete** - canceling may invalidate local cache or require full restart                |
| **Granular File Actions**                 | **Yes** - right-click table rows to sync single files or toggle skip status; interactive metric filters           | **Limited** - all-or-nothing Explorer batch queues                                                        | **None** - monolithic sync without individual item controls                                         |
| **Cloud & Subscription Requirements**     | **Zero** - 100% offline, local direct USB transfer                                                                | **Zero** - offline USB, but hampered by MTP driver stalls                                                 | **Required for Full Library** - requires Apple ID and paid iCloud storage plans for large libraries |
| **Stuck File Handling**                   | **Instant skip** with <kbd>S</kbd> key; blacklists failing asset without halting batch                            | **Unresponsive** - hangs entire Explorer window; requires killing task or unplugging device               | **Fails entire process** - aborts backup on unreadable files                                        |
| **Path & Unicode Integrity**              | **Sanitized** - strips invisible iOS Unicode direction markers (`\u{200E}`, `\u{200F}`, etc.)                     | **Unsanitized** - fails path checks or creates phantom folders on NTFS drives                             | **Abstracted** - stored inside proprietary iOS backup database structure                            |

---

## Preview

[![iPhone Backup Sync Dashboard](docs/screenshots/preview.png)](https://mahdis24.tech/iphone-backup-sync/demos/IBS_Demo.mp4)

> **Demo Video:** [Watch `IBS_Demo.mp4`](https://mahdis24.tech/iphone-backup-sync/demos/IBS_Demo.mp4) or view the interactive player on the [official website](https://mahdis24.tech/iphone-backup-sync/#demo-video).

---

## Installation & Windows SmartScreen

Download the latest `.exe` installer from the [GitHub Releases](https://github.com/mahdis24/iphone-backup-sync/releases/latest) page.

### Handling the "Unknown Publisher" Notice

When running the installer for the first time, Windows Defender SmartScreen may display a warning dialog stating _"Windows protected your PC"_ or _"Unknown Publisher"_.

> **Why does this happen?**  
> `iphone-backup-sync` is a free, community-driven open-source project. Code-signing certificates that suppress this prompt (Extended Validation / EV certificates) require costly annual subscriptions from commercial certificate authorities.

To run the application:

1. Click **More info** on the SmartScreen dialog.
2. Click **Run anyway**.

### Verify Your Download (SHA-256)

Before running the installer, you can verify its integrity against the SHA-256 fingerprint published on the [GitHub Releases](https://github.com/mahdis24/iphone-backup-sync/releases/latest) page (or `SHA256SUMS.txt` on newer releases):

```powershell
Get-FileHash "$HOME\Downloads\<installer-filename>.exe" -Algorithm SHA256
```

Compare the resulting hash with the `sha256` digest listed next to the `.exe` asset on GitHub Releases (or in `SHA256SUMS.txt`). For releases with GitHub build provenance attestations, you can also verify build origin with the GitHub CLI:

```powershell
gh attestation verify "$HOME\Downloads\<installer-filename>.exe" --owner mahdis24
```

**Security & Open-Source Assurance:**

- The complete source code is publicly accessible and auditable in this repository.
- Binaries are built transparently in isolated virtual machines using GitHub Actions (`.github/workflows/release.yml`).
- No telemetry, analytics, or external network requests are executed at any time.
- You can inspect the automated build logs or build the binary locally from source.

---

## Recommended iPhone Settings & Troubleshooting

To avoid mid-transfer iOS transcoding failures (`"Incomplete transfer"` / `"Oversized transfer"` byte mismatches) and MTP stream errors (`0x8007065D`, `0x80042007`, `0x8007001E`) over USB, configure your device:

1. Open **Settings** on your iPhone.
2. Navigate to **Photos**.
3. Scroll to the bottom under **Transfer to Mac or PC** and select **Keep Originals**.
4. If you use **iCloud Photos**, select **Download and Keep Originals** instead of **Optimize iPhone Storage** so full-resolution files are stored locally on the device (cloud-only placeholders cannot be streamed over USB MTP and can trigger `0x8007065D` or `0x80042007` errors).

Selecting _Keep Originals_ prevents iOS from attempting on-the-fly HEIC-to-JPEG or ProRes/H.264 transcoding, which can cause reported `WPD_OBJECT_SIZE` values to differ from the transcoded stream length (`"Incomplete transfer"` or `"Oversized transfer"`) as well as MTP stream timeouts. On iOS, edited photos (`IMG_E*.JPG`) and `.AAE` adjustment sidecars are served dynamically by the MTP layer and can still fail with `0x8007001E`, `0x80042007`, or size mismatches even when _Keep Originals_ is enabled; if retries keep failing (or if Windows already saved a valid copy flagged as a `_new` mismatch), export the edited photo via iCloud, AirDrop, or the Files app, verify it on your PC, and right-click to **Skip** the entry in the app. For large libraries, keep your iPhone unlocked on the home screen during the scan, prefer a direct motherboard USB port rather than an unpowered hub, leave **Keep backup drive & PC awake during scan/sync** enabled when backing up to external HDDs, and verify **Backup Directory** points to your existing backup drive/folder if **Total in Backup** shows `0`. If a USB disconnect or drive freeze interrupts a scan or sync, use **Resume Scan**, **Retry Backup Check**, or **Start Sync** to continue from saved progress. If an **Incomplete scan detected** warning reports far fewer files or folders than expected, unplug the USB cable (re-scanning while still plugged in can keep reading a cached Windows WPD / iOS MTP session), unlock your iPhone on the Home Screen, reconnect, and re-scan; if **Windows File Explorer > Apple iPhone > Internal Storage > DCIM** still shows missing folders after replugging, restart your iPhone to rebuild its MTP folder index. If the warning appears only because you intentionally deleted older backed-up media from your iPhone and verified that all current files are shown, click **Confirm Full Scan** to save the reduced count as your new device baseline so subsequent scans compare against it instead of the cumulative backup total.

---

## Core Features

- **Smart Device Detection & Source Selector:** Automatically identifies connected iPhones via Apple USB Vendor ID (`VID_05AC`) and WPD/MTP device properties (`WPD_DEVICE_MODEL`, `WPD_DEVICE_MANUFACTURER`, `WPD_DEVICE_TYPE`, `WPD_DEVICE_PROTOCOL`), prioritizes iPhones ahead of external storage drives, never auto-selects USB mass-storage volumes, and provides a grouped **Source** selector in the top bar when multiple devices are connected.
- **Direct WPD & MTP Streaming:** Directly interfaces with the Windows Portable Devices COM subsystem (`IPortableDeviceManager`, `IPortableDevice`, `IPortableDeviceContent`, `IStream`) and compatible with `ifuse` / `libimobiledevice` architectures, eliminating Explorer shell crashes.
- **Session Lifecycle & Concurrency Safety:** Scoped `WpdDeviceGuard`, `ComGuard` (`S_OK`-scoped `CoUninitialize`), `ScanTaskGuard`, and `SyncTaskGuard` RAII designs paired with `op_lock` ensure `device.Close()` and atomic state flags are always cleaned up, preventing concurrent scan/sync races or locked MTP sessions.
- **Multi-Stage Real-Time Scan Progress:** Transparent progress visualization displaying exact stages (`connecting`, `enumerating`, `indexing`, `classifying`), live file counters, and bounded percentage completion.
- **Scan & Sync Cancellation:** Instant, safe cancellation for active scans and ongoing batch transfers (including during retry path lookups) with automatic purging of temporary `.part` artifacts without blacklisting cancelled items, plus automatic stop protection if the destination disk runs out of space.
- **Virtualized High-Volume Table & Throttled IPC Progress:** Windowed row rendering, shallow reactivity, `O(1)` live metric updates, per-file reset progress bars, and throttled transfer progress events keep the dashboard responsive and counters synchronized even with 100,000+ media files.
- **Custom Context Menu & Granular Actions:** Right-click any table row to immediately sync that specific file or toggle its inclusion in the persistent skip list.
- **Interactive Metric Filters:** Summary cards (Total on iPhone, Total in Backup, NEW Files, Size Mismatch, Already Backed Up, Blacklisted) act as live filters for the table, with a dedicated "Failed" filter for unreadable items that automatically returns to pending when resolved.
- **Resilient Sync Error Recovery:** Files encountering MTP read or stream faults (such as `0x8007001E`, `0x8007065D`, `0x80042007` `PTP/MTP IncompleteTransfer`, `"Incomplete transfer"`, or `"Oversized transfer"`) are inspected via `GetSupportedResources`, reported with filenames alongside WPD object IDs, tagged with `ERROR` status and actionable troubleshooting hints (including edited `IMG_E*` / `.AAE` guidance), skip redundant session reopens on deterministic `"Oversized transfer"` mismatches and repeated identical `"Incomplete transfer"` errors, and abort oversized streams immediately instead of waiting for EOF.
- **Resilient DCIM Scanning & Diagnostics:** Iteratively traverses the iPhone storage root (closing each folder's WPD enumerator before descending), falls back to full property reads and reopens wedged WPD sessions on transient faults, records non-partial file, folder, and `DCIM` subfolder baselines (`scan_baselines.json`) to retry truncated `DCIM` enumerations early, prioritizes an established device baseline over cumulative backup totals (with a **Confirm Full Scan** action to update the baseline after intentional deletions on the phone), reports traversed folder counts, flags suspected partial scans as **Scan Incomplete** instead of **"Scan complete"**, and surfaces warning banners for unreadable objects or missing/unmounted backup directories.
- **Resumable Scan Checkpoints & Decoupled Backup Check:** Incrementally persists discovered files (`scan_files.jsonl`) and remaining folder paths (`scan_state.json`) during scans so USB disconnects or restarts can **Resume Scan** from remaining folders, and caches completed non-partial device scans so external drive indexing failures can run **Retry Backup Check** (or **Load & Check Backup** after restart) without re-scanning the iPhone.
- **External Drive Keep-Alive & System Wake Lock:** Optionally (enabled by default) flushes a hidden `.iphone-backup-sync.keepalive` marker in the destination directory every 45 seconds and holds a Windows `SetThreadExecutionState` wake lock so external USB HDDs and the PC stay awake during long scans and transfers.
- **Graceful Disconnect Pause & Per-Folder ID Cache:** Waits through a brief reconnect grace window if the iPhone disconnects or the backup drive freezes mid-sync, then pauses cleanly with remaining items intact instead of failing the rest of the queue, preserves loaded scan results across transient unplugs, and refreshes stale WPD object IDs per folder in one pass.
- **Byte-Exact Diffing & Classification:** Scans destination folders via indexed hash maps, classifying assets into:
  - `NEW`: Asset does not exist in target backup directory.
  - `MISMATCH`: Asset exists with a different file size.
  - `VERIFIED_IGNORED`: Asset exists with exact byte match, or an exact-sized `_new` variant is already present.
  - `SKIPPED`: Asset is listed in the persistent skip list.
  - `ERROR`: Asset encountered a device read or transfer fault.
- **Non-Destructive Conflict Resolution:** Size-mismatched files are saved with a `_new` suffix (e.g., `IMG_1234_new.HEIC`). If an identical-sized `_new` file already exists, it is marked as backed up and skipped automatically.
- **Resilient Chunked Streaming & Path Validation:** Validates relative destination paths against traversal (`is_safe_relative_path`), streams media in 64 KB - 256 KB buffers directly into temporary `.part` files, stops cleanly on COM `S_FALSE` EOF, aborts early if a stream exceeds its reported size, verifies exact byte counts, and atomically renames to the final destination.
- **Crash Recovery & Lockfile Tracking:** Employs a `current_copying.tmp` lockfile. If an MTP disconnection or system shutdown occurs mid-copy, incomplete `.part` fragments are automatically cleaned up on the next scan and surfaced in the UI notice without blacklisting the interrupted asset.
- **Dynamic Path Resolution & Session Resilience:** Opens read-only WPD sessions (`GENERIC_READ`), verifies non-cached scanned/checkpointed object IDs against the expected filename before streaming (`verify_object_matches_filename`), resolves stale WPD object IDs across top-level and nested storage containers via hierarchical path lookup (`find_object_id_by_path`), and closes and reopens sessions with bounded backoff if transient MTP faults occur (`0x8007001F`, `0x80070015`, `0x8007065D`, `0x80042007`).
- **Locale-Agnostic Storage Traversal:** Detects device media containers regardless of Windows display language (German, Spanish, French, etc.) without relying on hardcoded English folder labels.
- **Case-Insensitive Path & Skip List Handling:** Ensures both backup diffing and `skip_list.json` lookups/removals operate case-insensitively across differing extension or folder casing (such as `.heic` vs `.HEIC` or `100apple` vs `100APPLE`), serialized safely via `SKIP_LIST_LOCK`.
- **Instant Skip Shortcut (<kbd>S</kbd>):** Press <kbd>S</kbd> (without modifier keys, outside text inputs) or click **Skip Current** to immediately drop an in-flight file, delete its partial fragment, add it to `skip_list.json`, and proceed with the remaining queue.
- **Skip List Management:** Searchable UI table to inspect blacklisted files, remove specific entries, or clear the entire skip list.
- **Unicode Path Sanitization:** Strips invisible Unicode direction control markers (`\u{200E}`, `\u{200F}`, `\u{202A}`..=`\u{202E}`) from iOS metadata to ensure valid NTFS paths.
- **Real-Time Transfer Metrics:** Displays current file progress, overall batch percentage, streaming throughput (MB/s), and live per-batch status banners.
- **Offline & Private:** Operates strictly over local USB with zero telemetry or network calls.

---

## Architecture

```
iphone-backup-sync/
├── src/                          # Vue 3 + TypeScript Frontend
│   ├── components/               # Modular UI components (header, controls, progress, tables, context menu)
│   ├── composables/              # Reactive state & IPC composables (useDevices, useSkipList, useBackupSync)
│   ├── utils/                    # Formatting and error-message helpers
│   ├── App.vue                   # Root dashboard orchestrator
│   ├── types.ts                  # Serde-synchronized TypeScript data contracts
│   ├── style.css                 # Shared dark-mode styling, buttons, tables, custom scrollbars
│   └── main.ts                   # Application bootstrap
├── src-tauri/                    # Rust Backend (Tauri v2)
│   ├── nsis/
│   │   └── installer.nsi         # Custom NSIS template supporting seamless in-place upgrades
│   ├── src/
│   │   ├── wpd/                  # Windows Portable Devices (discovery, scan, streaming transfer)
│   │   ├── sync/                 # Diffing engine, scan checkpoints, drive keep-alive, crash recovery, skip-list, and resilient sync
│   │   ├── lib.rs                # Tauri command dispatch and IPC event emitters
│   │   └── main.rs               # Executable entrypoint
│   ├── Cargo.toml                # Rust dependencies (windows, tokio, walkdir, serde)
│   └── tauri.conf.json           # Tauri v2 application configuration & bundle settings
└── .github/workflows/            # GitHub Actions CI/CD pipelines
    ├── ci.yml                    # Automated formatting, linting, and build verification
    └── release.yml               # Automated release packaging via tauri-action
```

---

## Building from Source

### Prerequisites

- **Operating System:** Windows 10 or 11 (64-bit).
- **Rust Toolchain:** Stable `x86_64-pc-windows-msvc` toolchain ([rustup.rs](https://rustup.rs/)).
- **Node.js runtime or Bun:** [Bun](https://bun.sh/) (v1.0+) or [Node.js](https://nodejs.org/) (v18+).
- **C++ Build Tools:** [Visual Studio C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with Windows SDK.

### 1. Clone the Repository

```bash
git clone https://github.com/mahdis24/iphone-backup-sync.git
cd iphone-backup-sync
```

### 2. Install Frontend Dependencies

Using Bun (recommended):

```bash
bun install
```

Using npm:

```bash
npm install
```

### 3. Run in Development Mode

```bash
bun run tauri dev
# or: npm run tauri dev
```

### 4. Run Quality Checks & Linters

```bash
# Frontend type check & build
bun run build
# or: npm run build

# Rust formatting check
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check

# Rust Clippy linter
cargo clippy --manifest-path src-tauri/Cargo.toml -- -D warnings

# Rust unit tests
cargo test --manifest-path src-tauri/Cargo.toml
```

### 5. Build Standalone Installer & Binary

```bash
bun run tauri build
# or: npm run tauri build
```

Compiled binaries and NSIS installer (`.exe`) are output to:
`src-tauri/target/release/bundle/nsis/`

---

## Usage Workflow

1. Connect your iPhone to your Windows PC with a high-quality USB cable.
2. Unlock your iPhone and tap **Trust This Computer** if prompted.
3. Launch **iPhone Backup Sync**. The detected device will appear in the top-right status badge.
4. Click **Browse...** to select your target backup directory on any internal, external, or networked drive. Keep **Keep backup drive & PC awake during scan/sync** checked when writing to external USB HDDs.
5. Click **Scan iPhone**. Monitor live progress across MTP connection, device enumeration, backup indexing, and diff comparison. Click **Cancel Scan** at any time to abort, or use **Resume Scan** / **Retry Backup Check** if a USB disconnect or drive error interrupts the scan.
6. Review the classified file table or click summary metric cards to filter by file category (`NEW`, `Size Mismatch`, `Verified Ignored`, `Failed`, etc.).
7. (Optional) Right-click any file row to **Sync this file** individually or toggle **Skip file**.
8. Click **Start Sync** to initiate incremental chunked copying. If a connection drop pauses the transfer, reconnect your device or drive and click **Start Sync** again to resume pending files.
9. Use <kbd>S</kbd> or **Skip Current** at any point during active transfer to skip an unresponsive asset, or click **Stop Sync** to cleanly abort the entire operation without leaving incomplete files.

---

## Shortcuts & Controls

| Control / Action         | Trigger                                | Purpose                                                                                                  |
| :----------------------- | :------------------------------------- | :------------------------------------------------------------------------------------------------------- |
| **Row Context Menu**     | Right-click table row                  | Open actions menu ("Sync this file", "Skip file")                                                        |
| **Close Context Menu**   | <kbd>Esc</kbd> / Click outside         | Dismiss the active context menu                                                                          |
| **Skip Current File**    | <kbd>S</kbd> / **Skip Current** button | Abort in-flight file, delete `.part` fragment, and add to skip list (ignores modifier combos and inputs) |
| **Stop Synchronization** | **Stop Sync** button                   | Terminate batch transfer immediately and safely purge partial files                                      |
| **Cancel Scan**          | **Cancel Scan** button                 | Abort ongoing device scan and indexing without freezing                                                  |
| **Resume / Retry / Discard** | Checkpoint banner actions              | Resume an interrupted scan, retry backup check without re-scanning iPhone, or discard saved scan state   |
| **Confirm Full Scan**        | Partial-scan warning banner button     | Save the current scan counts as the new device baseline after intentional deletions on the iPhone        |
| **Keep Drive &amp; PC Awake** | Control bar checkbox              | Periodically keep external backup HDDs active and prevent Windows idle sleep during scans and transfers   |
| **Category Filters**     | Click metric cards / tabs              | Filter table by status (`All Pending`, `New`, `Mismatch`, `Failed`, `Skip List`)                         |

---

## Contributing

Contributions and issue reports are welcome. Please consult [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) before opening a pull request.

---

## License & Security

- **License:** Distributed under the [MIT License](LICENSE).
- **Security:** Review [SECURITY.md](SECURITY.md) for vulnerability disclosure procedures.
- **Changelog:** Review [CHANGELOG.md](CHANGELOG.md) for version release history.
- **Author:** Created by [Mahdi Salek](https://mahdis24.tech) ([@mahdis24](https://github.com/mahdis24)).
