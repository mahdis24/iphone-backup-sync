# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.3] - 2026-12-30

### Fixed

- **`0x80042007` Recovery & Error Context (`wpd/mod.rs`, `wpd/transfer.rs`, `sync/transfer.rs`)**:
  - Added `0x80042007` (`PTP/MTP IncompleteTransfer`) to `is_recoverable_wpd_error` so the sync loop refreshes stale object IDs and reopens/retries the WPD session instead of failing immediately.
  - Annotated `0x80042007` errors in `open_object_stream` with `[PTP/MTP IncompleteTransfer]` while preserving additional resource diagnostics joined with `; `.
  - Added `with_filename_context` so low-level stream errors display the filename alongside the WPD object ID (e.g. `Failed to get file stream for IMG_E3016.JPG (o4BB5): 0x80042007`), and expanded `append_troubleshooting_hint` with guidance for `0x80042007`, `0x8007001E`, `Oversized transfer`, and edited `IMG_E*` / `.AAE` files.
- **Pre-Flight Object Identity Check & Oversized Stream Guard (`wpd/transfer.rs`, `sync/transfer.rs`)**:
  - Added `verify_object_matches_filename` (`ObjectIdentityCheck`) to verify non-cached scanned/checkpointed object IDs against `WPD_OBJECT_ORIGINAL_FILE_NAME` / `WPD_OBJECT_NAME` before streaming, refreshing the folder ID map on mismatch and preventing unverified stale IDs from being re-streamed after a session reopen.
  - Added `check_oversized_during_read` and `validate_transfer_size` to abort immediately and remove `.part` fragments when `bytes_copied` exceeds `expected_size` (reporting `Oversized transfer` instead of `"stream terminated prematurely"`, without triggering a redundant re-download).
  - Updated `stream_file_to_disk` to break cleanly out of the `IStream::Read` loop when COM returns `S_FALSE` after writing the final valid bytes.

## [0.6.2] - 2026-12-24

### Added

- **Confirm Full Scan & Baseline Override (`sync/checkpoint.rs`, `sync/mod.rs`, `sync/scanner.rs`, `lib.rs`, `StatusBanners.vue`, `useBackupSync.ts`, `types.ts`)**:
  - Added the `confirm_scan_baseline` Tauri command and a **Confirm Full Scan** button inside the partial-scan warning banner (`PartialScanWarningState`) so users who intentionally deleted older backed-up media from their iPhone can save the reduced library size to `scan_baselines.json` and `localStorage`.
  - Added `dcim_subfolders` to `ScanResult` so user-confirmed baselines retain `DCIM` subfolder truncation protection.

### Fixed

- **False-Positive Partial Scan Warnings After Phone Cleanup (`sync/checkpoint.rs`, `useBackupSync.ts`)**:
  - Updated `assess_partial_scan` so `dropped_below_backup_files` only triggers when a device has no saved baseline yet (`!has_baseline`), allowing confirmed baselines to override cumulative backup file totals while still catching future MTP truncations against the device's own baseline.
  - Updated `useBackupSync.ts` to prefer persisted backend baselines over stale `localStorage` counts and isolate partial-scan warnings from generic `syncWarning` alerts.

## [0.6.1] - 2026-12-14

### Added

- **Scan Baselines & Early `DCIM` Truncation Retry (`sync/checkpoint.rs`, `wpd/scan.rs`, `lib.rs`, `useBackupSync.ts`) ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**:
  - Persists per-device non-partial scan baselines (`scan_baselines.json` for `files_count`, `folders_scanned`, and `dcim_subfolders`) alongside frontend folder-count baselines (`iphone_backup_sync_last_scan_folders`).
  - Added `should_retry_dcim_enumeration` in `scan_files_resumable` to immediately reopen the WPD session and re-enumerate `DCIM` once if `DCIM` returns fewer than 80% of its previously recorded subfolders.
  - Added `is_partial_scan`, `previous_scan_files`, and `previous_scan_folders` to `ScanResult` via `assess_partial_scan`.

### Fixed

- **Incomplete Scan Status, Checkpoint Guard & Recovery Guidance (`lib.rs`, `ScanProgressCard.vue`, `useBackupSync.ts`) ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**:
  - Stopped reporting suspected partial scans (file count, folder count, or backup-size drops below 80%) as **"Scan complete"** in `scan-progress` (`incomplete` stage) and the `syncNotice` banner.
  - Cleared partial scan checkpoints instead of persisting them as `DeviceScanComplete` (avoiding **Load & Check Backup** prompts for truncated scans), and guarded baseline writes against both `hasPrevDrop` and `hasBackupMismatchDrop` so partial first scans never poison saved baselines.
  - Updated the partial-scan warning banner to instruct users to physically unplug and reconnect the USB cable while unlocked (to reset cached Windows WPD / iOS MTP sessions), verify `DCIM` in Windows File Explorer, and restart the iPhone if needed.

## [0.6.0] - 2026-12-06

### Added

- **Persisted & Resumable Scan Checkpoints (`sync/checkpoint.rs`, `wpd/scan.rs`, `lib.rs`, `StatusBanners.vue`, `useBackupSync.ts`) ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**:
  - Incrementally persists discovered files (`scan_files.jsonl`) and remaining DFS folder paths (`scan_state.json` with raw WPD paths) in `app_data_dir`, ignoring truncated trailing lines and zero-progress checkpoints.
  - Added `get_scan_checkpoint`, `discard_scan_checkpoint`, and `resume` scan support with UI banners to **Resume Scan** after a USB disconnect, **Retry Backup Check** when local backup indexing fails, or **Load & Check Backup** on app restart without re-scanning the iPhone.
- **External Backup Drive Keep-Alive & Windows Wake Lock (`sync/keep_alive.rs`, `sync/scanner.rs`, `ControlBar.vue`) ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**:
  - Added `DriveKeepAliveGuard` (flushing a hidden `.iphone-backup-sync.keepalive` marker every 45 seconds while `backup_dir` exists, ignored during backup indexing and cleaned up on exit) and `WakeLockGuard` (`SetThreadExecutionState`) to prevent external USB HDD spin-down and PC idle sleep during long scans and transfers.
  - Added a persistent **Keep backup drive & PC awake during scan/sync** toggle in `ControlBar.vue` (enabled by default).
- **Per-Folder Object-ID Refresh Cache (`wpd/scan.rs`, `sync/transfer.rs`)**:
  - Added `list_folder_object_ids` and a per-folder ID cache in `execute_sync` so stale WPD object IDs from resumed scans or reopened sessions are refreshed once per folder instead of walking from `"DEVICE"` on every file.

### Fixed

- **Clean Sync Pause on iPhone Disconnect or Frozen Backup Drive (`sync/transfer.rs`, `wpd/mod.rs`, `useBackupSync.ts`) ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**:
  - Added USB disconnect codes (`0x8007048F`, `0x80070037`, `0x80070016`, `0x800703E3`) to `is_recoverable_wpd_error` and immediate disconnect verification across changing WPD error classes (`reopen_device_with_grace`).
  - Added transient root retries in `index_backup_directory` and `is_destination_unavailable_error` retries/clean pause in `execute_sync` (`os error 21`, `1167`, `1117`, `433`, `55`, `3`, `121`) instead of marching through the remaining queue and marking unattempted files as `ERROR`.
  - Preserved loaded `scannedFiles` across transient device disconnects/refreshes unless switching to a different physical device, and stopped silently continuing past recoverable WPD errors on top-level storage containers during scans.

## [0.5.1] - 2026-12-05

### Fixed

- **Silent WPD Folder Skips & Scan Session Recovery (`wpd/scan.rs`, `wpd/mod.rs`) ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**:
  - Replaced recursive `EnumObjects` traversal with an iterative DFS loop that closes each folder's `IEnumPortableDeviceObjectIDs` handle before descending into subfolders, avoiding nested open enumerators on large libraries.
  - Removed silent `Err(_) => continue` / empty-metadata skips on `GetValues`: falls back from selective scan keys to full property reads (`None`), checks `EnumObjects` when type and size are missing, retries and cleanly reopens the WPD session on transient errors (re-resolving folder paths when needed), fails on persistent bus/session drops, and records any non-fatal unreadable objects in `scan_warnings`.
  - Shared `is_recoverable_wpd_error` and `sleep_interruptible` helpers between WPD scanning and sync transfers (`sync/transfer.rs`).
- **Backup Directory Diagnostics (`sync/scanner.rs`, `sync/mod.rs`, `lib.rs`)**:
  - Updated `index_backup_directory` to return `BackupIndex` (`entries`, `dir_exists`, `read_errors`), fail on non-directory or inaccessible root paths, and count unreadable subdirectories/files instead of silently ignoring `WalkDir` errors.

### Added

- **Scan & Backup Warning Banners (`StatusBanners.vue`, `useBackupSync.ts`, `types.ts`)**:
  - Added a dedicated `syncWarning` banner in `StatusBanners.vue` that alerts the user when the configured backup directory does not exist yet (`Total in Backup: 0`), when backup entries fail to read, when WPD scan warnings occur, or when discovered device files drop below 80% of the previous scan or existing backup count.
  - Included traversed folder counts (`across N folders`) in the scan completion notice.

## [0.5.0] - 2026-12-04

### Added

- **App Version Badge (`AppHeader.vue`)**: Displays the runtime application version (`vX.Y.Z`) as a pill badge beside the title in the top bar.

### Changed

- **Seamless In-Place NSIS Upgrades (`src-tauri/nsis/installer.nsi`, `tauri.conf.json`)**: Skips the "Uninstall before installing" prompt when upgrading an existing NSIS installation, overwriting binaries and updating registry metadata in-place while preserving user settings.
- **Modular Frontend & Backend Architecture**: Split `App.vue` into focused components (`src/components/`), composables (`src/composables/`), and utilities (`src/utils/format.ts`), and split `wpd.rs` and `sync.rs` into `src-tauri/src/wpd/` and `src-tauri/src/sync/` submodules.

## [0.4.7] - 2026-12-03

### Fixed

- **iPhone Device Identification & Mass-Storage Exclusion (`wpd.rs`, `App.vue`) ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**:
  - Classified Windows Portable Devices into `iphone`, `apple_device`, `portable_device`, and `mass_storage` categories using PnP identifiers (`vid_05ac`, `usbstor`, `storage#volume`, `#disk&`, `wpdbusenumroot`, `swd#wpdbusenum#_??_`) and WPD device properties (`WPD_DEVICE_MODEL`, `WPD_DEVICE_MANUFACTURER`, `WPD_DEVICE_PROTOCOL`, `WPD_DEVICE_TYPE`).
  - Prevented external HDDs and USB storage volumes (including drives labeled `"iPhone Backup"` or unnamed drives) from being misclassified as an iPhone or auto-selected as the default source device.
  - Sorted enumerated devices so iPhones and Apple devices are prioritized ahead of other portable devices and mass-storage drives.

### Added

- **Manual Source Device Selector (`App.vue`, `types.ts`)**:
  - Added a grouped **Source** device selector in the top bar (`iPhone & Apple Devices`, `Other Portable Devices (MTP / PTP)`, and `External Drives / Storage Volumes`) so users can explicitly choose the source device when multiple portable devices are connected.
  - Cleared prior scan state when switching source devices, and added a warning banner plus confirmation prompt if a mass-storage drive is manually selected.

## [0.4.6] - 2026-11-29

### Fixed

- **Start Sync & Concurrency Lifecycle (`lib.rs`, `App.vue`)**:
  - Serialized scan and sync startup checks via `AppState::op_lock` so concurrent scans, concurrent syncs, or simultaneous scan + sync invocations are rejected atomically.
  - Added `ScanTaskGuard` and `SyncTaskGuard` RAII drop guards so `is_scanning` / `is_syncing` flags are always released and `start_sync` emits a terminal `"aborted"` event even if the background task exits abnormally or fails initial device open.
  - Rejected empty `device_id`, empty `backup_dir`, or empty pending queues up front in `scan_device` and `start_sync`, and prevented `cancelScan()` from resetting `isScanning` before the backend task finishes.
  - Added `isCancellingScan` state, ignored stale `scan-progress` events after scan ends, disabled device `Refresh` during scans, and disabled destructive skip-list actions while a scan or sync is active.
- **WPD Enumeration, Memory & Path Resolution (`wpd.rs`)**:
  - Freed COM `PWSTR` device IDs immediately in `get_connected_devices` even on early error exits, and restricted `ComGuard` cleanup to threads where `CoInitializeEx` returned `S_OK`.
  - Updated `traverse_object` and `scan_files` to surface the underlying WPD error when top-level storage containers fail `EnumObjects` instead of silently reporting `0` files.
  - Updated `resolve_path_from_parent` in `find_object_id_by_path` to traverse nested transparent storage-root / `WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT` containers consistently with `traverse_object`.
  - Removed the redundant `dest_path.exists()` pre-check before atomic `std::fs::rename` and ensured `.part` fragments are removed if `progress_cb` or `rename` fails.
- **Incomplete Transfer Handling & Path Safety (`sync.rs`)**:
  - Added `append_troubleshooting_hint` so `"Incomplete transfer"` errors surface the iPhone **Settings > Photos > Transfer to Mac or PC -> Keep Originals** guidance alongside `0x8007065D` hints.
  - Avoided redundant WPD session reopens and re-downloads once repeated `"Incomplete transfer"` retries return identical byte counts deterministically.
  - Added `is_safe_relative_path` validation in `execute_sync`, case-insensitive `.part` filtering in `index_backup_directory`, atomic `SKIP_LIST_LOCK` protection for `skip_list.json` operations, and completion emission prior to cancel break when a file finishes renaming right as cancel is requested.
  - Surfaced `recovered_files` in `ScanResult` so interrupted crash-recovery cleanups are reported in the UI notice.
- **UI State, Skip List Case Consistency & Progress Display (`App.vue`, `types.ts`)**:
  - Fixed case-insensitive skip-list lookups (`normalizeSkipKey`, dual exact/lowercase index in `findScannedFile`) and fixed `existing_size != null` checks (handling JSON `null` from Rust `Option::None`) so unskipped `NEW` files are no longer misclassified as `MISMATCH`.
  - Replaced in-place `shallowRef` element mutation in `clearAllSkipList` with immutable array mapping and index rebuild.
  - Removed erroneous `total_backup_files` increments during sync, cleared `currentProgress` at sync start, keyed the current-file progress bar (`currentFileBarKey`) to prevent backward CSS transitions between files, clamped `formatBytes` / `formatSpeed` / percent calculations, and updated live sync banners with per-batch counts.
  - Filtered the Skip List tab by `searchQuery`, auto-switched away from the `"Failed"` tab when `error_count` drops to `0`, restricted the <kbd>S</kbd> skip shortcut against modifier keys and key-repeat, added stale backup-directory change confirmation before syncing, and expanded context-menu edge clamping and window `blur`/`resize` dismissal.

### Added

- **Additional Sync Unit Tests (`sync.rs`)**: Added unit tests for `is_safe_relative_path`, case-insensitive skip-list + crash-recovery classification (`test_skip_list_case_insensitive_and_crash_recovery`), and `append_troubleshooting_hint`.

## [0.4.5] - 2026-11-28

### Fixed

- **Large-Library UI Freeze & Progress Counter Lag ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**: Virtualized the file table (`44px` fixed row windowing) so only visible rows are rendered in the DOM instead of 70,000-120,000+ rows at once, switched `scannedFiles` to `shallowRef`, replaced `O(N)` per-file summary scans with `O(1)` incremental status transitions, coalesced table refreshes, and throttled per-file `"copying"` IPC progress events so UI counters stay synchronized with disk writes and **Stop Sync** remains responsive.
- **Disk-Full Abort & Stop Responsiveness**: Tagged Windows storage-full I/O errors (`os error 39` / `112`), stopped `execute_sync` immediately on fatal disk-full errors instead of looping through the remaining queue, surfaced fatal abort messages in the error banner, added `isCancellingSync` button feedback, and checked cancellation flags inside `find_object_id_by_path`.
- **Silent WPD Scan Truncation**: Updated `traverse_object` to return an error instead of silently succeeding when `EnumObjects` fails on `"DEVICE"` or a media subfolder, or when `IEnumPortableDeviceObjectIDs::Next` fails mid-enumeration, and fetched only the 4 required WPD property keys during `scan_files`.
- **Duplicate Scan Event & Pending Payload**: Removed duplicate initial `"Opening session with iPhone..."` emission in `scan_device` and updated `startSync` to send only pending files over IPC.

## [0.4.4] - 2026-11-26

### Fixed

- **WPD Stream Resource Validation & `0x8007065D` Recovery ([#2](https://github.com/mahdis24/iphone-backup-sync/issues/2))**: Added `GetSupportedResources` inspection with safe `WPD_RESOURCE_GENERIC` fallback (when `WPD_RESOURCE_DEFAULT` is absent) and `WPD_RESOURCE_ATTRIBUTE_CAN_READ` diagnostics when `GetStream` fails.
- **Clean WPD Session Reopening & Backoff**: Updated `execute_sync` to recover from `0x8007065D` (`ERROR_DATATYPE_MISMATCH`), `0x8007001E`, `0x800700AA`, `0x80070490`, stream read errors, and incomplete transfers by dropping the old `WpdDeviceGuard` before waiting and opening a fresh session, with bounded reopen backoff across consecutive failures so large queues do not stall.
- **Read-Only WPD Access & COM Lifecycle**: Configured `WPD_CLIENT_DESIRED_ACCESS` to `GENERIC_READ`, updated `ComGuard` to only call `CoUninitialize` when `CoInitializeEx` succeeded, and updated `find_object_id_by_path` to search across all top-level `"DEVICE"` containers using targeted property keys.
- **Live "Total in Backup" Counter & `O(1)` Row Lookups**: Incremented `summary.total_backup_files` in real time as synced files complete, and indexed `scannedFiles` by `relative_path` for fast progress event updates on large libraries.

### Added

- **Sync Engine Unit Tests**: Added unit tests in `src-tauri/src/sync.rs` covering WPD error classification, session reopen backoff scheduling, path normalization, and file diff classification.

## [0.4.3] - 2026-11-24

### Changed

- **UI Terminology & Label Polish**: Renamed the verified backed-up metrics counter to "Already Backed Up" for clear consumer-facing readability.
- **Interactive Onboarding Guidance**: Added dynamic empty-state guidance in the app indicating whether a device is connected, along with instructions to install Apple Mobile Device Support drivers if an iPhone is not detected.

## [0.4.1] - 2026-11-17

### Fixed

- **Strict Size Verification**: Validates total transferred bytes against expected size during streaming; incomplete or interrupted streams (such as USB connection stalls or device locks) now purge temporary `.part` fragments and report errors instead of silently renaming corrupted files to destination paths.
- **Dynamic Path Resolution & Session Resilience**: Added fallback hierarchical path lookup (`find_object_id_by_path`) and connection re-establishment to seamlessly resolve stale WPD object IDs and recover from transient MTP communication faults (e.g. error `0x8007001F`).
- **Locale-Agnostic Storage Root Detection**: Replaced hardcoded English `"Internal Storage"` matching with container-level root detection, enabling accurate DCIM discovery and synchronization on non-English Windows editions (e.g. Spanish, German, French).
- **Case-Insensitive Windows Path Diffing**: Backup index now uses case-folded keys for file path matching, preventing false `NEW` classifications and duplicate transfers caused by differing letter casing (e.g. `.heic` vs `.HEIC` or `100apple` vs `100APPLE`).
- **Safe Crash Recovery Handling**: Interrupted transfers detected via the `current_copying.tmp` lockfile now remove partial `.part` fragments without permanently blacklisting the interrupted file in `skip_list.json`.
- **Standardized `.part` Fragment Generation**: Unified temporary `.part` path computation and cleanup across all streaming, abort, and recovery routines.
- **UI State & Skip List Consistency**: Corrected local state updates to record `existing_size` upon sync completion, and fixed status calculation when removing files from the skip list whose sizes already match the local backup.

## [0.4.0] - 2026-11-15

### Added

- **Multi-Stage Real-Time Scan Progress**: Emits granular progress during device connection (5%), media enumeration (10% to 35%), local backup indexing (35% to 63%), and file classification (65% to 100%).
- **Transparent Scan Progress Card**: Replaced the generic indeterminate loading bar with real-time percentage indicators, phase descriptions, and live item counters (e.g. files discovered, files indexed, items diffed).
- **Scan Cancellation Support**: Added `cancel_scan` command and UI button to safely interrupt device scans at any stage via thread-safe atomic cancellation tokens.
- **Custom Context Menu**: Right-click context menu on file table rows featuring "Sync this file" for single-asset transfer and "Skip file" to toggle persistent skip list status.
- **Global Context Menu Suppression**: Disabled default browser context menu globally across the app window for a native desktop application experience.
- **Dedicated "Stop Sync" Button**: Allows immediate cancellation of an active batch transfer with safe deletion of temporary `.part` files without blacklisting cancelled items.
- **Interactive Metric Card Filters**: All dashboard metric cards (Total on iPhone, Total in Backup, NEW Files, Size Mismatch, Verified Ignored, Blacklisted) now act as clickable table filters.
- **Resilient Sync Error Recovery**: Added `ERROR` status for files encountering device read faults (such as `0x8007001E`), recording specific error causes and providing a dedicated "Failed" filter tab.

### Changed

- **WPD Session Lifecycle Management**: Implemented `WpdDeviceGuard` implementing `Drop` with `device.Close()` to ensure MTP sessions are cleanly closed, preventing locked device sessions.
- **Terminal Batch Completion**: Sync engine reliably emits terminal completion events (`finished` or `aborted`) even when errors occur, ensuring transfer state and buttons always reset properly.

## [0.1.0] - 2026-11-13

### Added

- **Windows Portable Devices (WPD) Driver**: Direct COM communication via `IPortableDeviceManager` and `IPortableDeviceContent` for fast, resilient MTP traversal.
- **Unicode Direction Marker Sanitizer**: Automatic stripping of invisible directional Unicode characters (`\u{200E}`, `\u{200F}`, `\u{202A}`-`\u{202E}`) from file paths.
- **Byte-Exact Local Diffing**: High-speed recursive indexing using `walkdir`, classifying camera roll assets into `NEW`, `MISMATCH`, and `VERIFIED_IGNORED`.
- **Non-Destructive Size Mismatch Handling**: Safe writing to `<filename>_new.<ext>` on size mismatch to prevent data loss.
- **`_new` Variant Matching Rule**: Skips redownloading files if an existing `<stem>_new.<ext>` variant matches the iPhone asset size.
- **Streamed Chunk Copying**: Reads streams in 64KB-256KB chunks into `.part` files with atomic rename on completion.
- **Automatic Crash Recovery**: Uses `current_copying.tmp` lockfile to detect interrupted transfers and automatically blacklist stalled assets on next launch.
- **Instant Skip Mechanism**: Single-key (<kbd>S</kbd>) and UI button skip functionality to abort hanging assets, delete partial artifacts, and advance immediately.
- **Dark Mode Dashboard (Vue 3 + TypeScript)**:
  - Real-time progress bars with dual file and batch progress percentages and transfer speed (MB/s).
  - Metrics cards displaying total, new, mismatch, verified ignored, and blacklisted counts.
  - Interactive file tables with tabs (`All Pending`, `New Files`, `Size Mismatch (_new)`, `Skip List`, `All Files`).
  - Search filter by filename and directory path.
  - Sleek 6px custom scrollbar styling with zero window-level horizontal overflow.
