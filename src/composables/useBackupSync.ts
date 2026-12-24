import { computed, ref, shallowRef, watch, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import type {
  CheckpointBannerState,
  DeviceInfo,
  FileClassification,
  PartialScanWarningState,
  ScanCheckpointInfo,
  ScanProgressPayload,
  ScanResult,
  ScanSummary,
  ScannedFile,
  SyncProgressPayload
} from '../types'
import { getErrorMessage, normalizeSkipKey } from '../utils/format'

const STORAGE_KEY_BACKUP_PATH = 'iphone_backup_sync_destination'
const STORAGE_KEY_LAST_SCAN_COUNTS = 'iphone_backup_sync_last_scan_counts'
const STORAGE_KEY_LAST_SCAN_FOLDERS = 'iphone_backup_sync_last_scan_folders'
const STORAGE_KEY_KEEP_DRIVE_AWAKE = 'iphone_backup_sync_keep_drive_awake'

function loadSavedBackupPath(): string | null {
  try {
    const val =
      typeof window !== 'undefined' ?
        localStorage.getItem(STORAGE_KEY_BACKUP_PATH)
      : null
    return val && val.trim() ? val.trim() : null
  } catch {
    return null
  }
}

function loadSavedKeepDriveAwake(): boolean {
  try {
    const val =
      typeof window !== 'undefined' ?
        localStorage.getItem(STORAGE_KEY_KEEP_DRIVE_AWAKE)
      : null
    return val !== 'false'
  } catch {
    return true
  }
}

function loadDeviceCountMap(storageKey: string): Record<string, number> {
  try {
    const raw =
      typeof window !== 'undefined' ? localStorage.getItem(storageKey) : null
    if (!raw) return {}
    const parsed: unknown = JSON.parse(raw)
    return parsed && typeof parsed === 'object' ?
        (parsed as Record<string, number>)
      : {}
  } catch {
    return {}
  }
}

function saveDeviceCountEntry(
  storageKey: string,
  deviceId: string,
  count: number
) {
  try {
    if (typeof window === 'undefined') return
    const counts = loadDeviceCountMap(storageKey)
    if (count > 0) {
      counts[deviceId] = count
    } else {
      delete counts[deviceId]
    }
    localStorage.setItem(storageKey, JSON.stringify(counts))
  } catch {
    // Ignore storage errors in restricted webview contexts
  }
}

function formatScanCompleteNotice(
  filesCount: number,
  foldersScanned: number,
  newCount: number,
  mismatchCount: number,
  recoveredCount: number,
  prefixNote?: string
): string {
  const folderSuffix =
    foldersScanned > 0 ?
      ` across ${foldersScanned.toLocaleString()} folders`
    : ''
  const scanSummaryText = `Scan complete: ${filesCount.toLocaleString()} files discovered${folderSuffix} (${newCount.toLocaleString()} new, ${mismatchCount.toLocaleString()} size mismatch).`
  const baseText =
    prefixNote ? `${prefixNote} ${scanSummaryText}` : scanSummaryText
  if (recoveredCount > 0) {
    return `Warning: ${recoveredCount} interrupted transfer(s) were cleaned up and will be re-synced. ${baseText}`
  }
  return baseText
}

function createEmptySummary(): ScanSummary {
  return {
    total_iphone_files: 0,
    total_backup_files: 0,
    new_count: 0,
    mismatch_count: 0,
    verified_ignored_count: 0,
    skipped_count: 0,
    error_count: 0
  }
}

export interface UseBackupSyncOptions {
  selectedDevice: Ref<DeviceInfo | null>
  deviceCount: Ref<number>
  isSelectedAppleDevice: Ref<boolean>
  onResetView: () => void
  onSyncListFromScan: (skipList: string[]) => void
  onAppendSkipEntry: (relativePath: string) => void
}

/**
 * Coordinates backup directory persistence, device scanning, file indexing,
 * synchronization lifecycle, and real-time Tauri IPC progress events.
 */
export function useBackupSync(options: UseBackupSyncOptions) {
  const backupPath = ref<string>(loadSavedBackupPath() || 'C:\\iPhoneBackup')
  const keepDriveAwake = ref<boolean>(loadSavedKeepDriveAwake())
  const lastScannedBackupDir = ref<string | null>(null)
  const lastLoadedDeviceId = ref<string | null>(null)
  const scanCheckpoint = ref<ScanCheckpointInfo | null>(null)

  watch(backupPath, (val) => {
    try {
      if (typeof window !== 'undefined' && val) {
        localStorage.setItem(STORAGE_KEY_BACKUP_PATH, val)
      }
    } catch {
      // Ignore storage errors in restricted webview contexts
    }
  })

  watch(keepDriveAwake, (val) => {
    try {
      if (typeof window !== 'undefined') {
        localStorage.setItem(STORAGE_KEY_KEEP_DRIVE_AWAKE, String(val))
      }
    } catch {
      // Ignore storage errors in restricted webview contexts
    }
  })

  // Scan & file table state
  const isScanning = ref(false)
  const isCancellingScan = ref(false)
  const scanProgress = ref<ScanProgressPayload | null>(null)
  const scannedFiles = shallowRef<ScannedFile[]>([])
  const filesVersion = ref(0)
  const summary = ref<ScanSummary>(createEmptySummary())

  let versionBumpTimer: ReturnType<typeof setTimeout> | null = null
  let scannedFileIndexByPath = new Map<string, number>()
  let scannedFileIndexByLowerPath = new Map<string, number>()

  // Sync state
  const isSyncing = ref(false)
  const isCancellingSync = ref(false)
  const currentProgress = ref<SyncProgressPayload | null>(null)
  const currentFileBarKey = ref(0)
  const syncError = ref<string | null>(null)
  const syncWarning = ref<string | null>(null)
  const partialScanWarning = ref<PartialScanWarningState | null>(null)
  const isConfirmingBaseline = ref(false)
  const syncNotice = ref<string | null>(null)

  let prevProgressPath = ''
  let prevProgressBytes = 0
  let batchErrorCount = 0

  const isBusy = computed(() => isScanning.value || isSyncing.value)

  const checkpointBanner = computed<CheckpointBannerState | null>(() => {
    if (isScanning.value || isSyncing.value || !scanCheckpoint.value) {
      return null
    }
    const cp = scanCheckpoint.value
    const deviceLabel = cp.device_name || 'your iPhone'
    const countLabel = cp.files_count.toLocaleString()
    const currentDevice = options.selectedDevice.value
    const matchesSelected = currentDevice?.id === cp.device_id

    if (cp.stage === 'in_progress') {
      return {
        message: `Interrupted scan saved for "${deviceLabel}" (${countLabel} files found, ${cp.pending_folders_count.toLocaleString()} folders remaining).`,
        hint:
          matchesSelected ? null : (
            `Connect and select "${deviceLabel}" in Source above to resume.`
          ),
        actionLabel: 'Resume Scan',
        canResume: matchesSelected,
        variant: 'warning'
      }
    }

    if (
      scannedFiles.value.length > 0 &&
      lastLoadedDeviceId.value === cp.device_id
    ) {
      return null
    }

    const canLoadCompleted = currentDevice === null || matchesSelected
    const mismatchHint =
      currentDevice !== null && !matchesSelected ?
        `Select "${deviceLabel}" in Source above to load this scan.`
      : null

    if (syncError.value) {
      return {
        message: `iPhone scan finished (${countLabel} files saved), but checking the backup folder failed. Fix your backup drive and retry without re-scanning your iPhone.`,
        hint: mismatchHint,
        actionLabel: 'Retry Backup Check',
        canResume: canLoadCompleted,
        variant: 'warning'
      }
    }

    return {
      message: `Saved scan available for "${deviceLabel}" (${countLabel} files). Load and check your backup folder without re-scanning your iPhone.`,
      hint: mismatchHint,
      actionLabel: 'Load & Check Backup',
      canResume: canLoadCompleted,
      variant: 'info'
    }
  })

  async function refreshScanCheckpoint() {
    try {
      scanCheckpoint.value = await invoke<ScanCheckpointInfo | null>(
        'get_scan_checkpoint'
      )
    } catch (err: unknown) {
      console.warn('Failed to load scan checkpoint:', err)
    }
  }

  async function discardScanCheckpoint() {
    if (isBusy.value) return
    try {
      await invoke('discard_scan_checkpoint')
      scanCheckpoint.value = null
    } catch (err: unknown) {
      syncError.value = getErrorMessage(err, 'Failed to discard saved scan')
    }
  }

  function scheduleFilesVersionBump() {
    if (versionBumpTimer !== null) return
    versionBumpTimer = setTimeout(() => {
      versionBumpTimer = null
      filesVersion.value++
    }, 200)
  }

  function flushFilesVersionBump() {
    if (versionBumpTimer !== null) {
      clearTimeout(versionBumpTimer)
      versionBumpTimer = null
    }
    filesVersion.value++
  }

  function flushPendingVersionBump() {
    if (versionBumpTimer !== null) {
      flushFilesVersionBump()
    }
  }

  function rebuildScannedFileIndex(files: ScannedFile[]) {
    const exact = new Map<string, number>()
    const lower = new Map<string, number>()
    for (let i = 0; i < files.length; i++) {
      exact.set(files[i].relative_path, i)
      const lowerKey = normalizeSkipKey(files[i].relative_path)
      if (!lower.has(lowerKey)) {
        lower.set(lowerKey, i)
      }
    }
    scannedFileIndexByPath = exact
    scannedFileIndexByLowerPath = lower
  }

  function findScannedFile(relativePath: string): ScannedFile | undefined {
    let idx = scannedFileIndexByPath.get(relativePath)
    if (idx === undefined) {
      idx = scannedFileIndexByLowerPath.get(normalizeSkipKey(relativePath))
    }
    return idx !== undefined ? scannedFiles.value[idx] : undefined
  }

  function transitionFileStatus(
    file: ScannedFile,
    nextStatus: FileClassification,
    errorMsg?: string
  ) {
    const prevStatus = file.status
    if (prevStatus !== nextStatus) {
      if (prevStatus === 'NEW') {
        summary.value.new_count = Math.max(0, summary.value.new_count - 1)
      } else if (prevStatus === 'MISMATCH') {
        summary.value.mismatch_count = Math.max(
          0,
          summary.value.mismatch_count - 1
        )
      } else if (prevStatus === 'VERIFIED_IGNORED') {
        summary.value.verified_ignored_count = Math.max(
          0,
          summary.value.verified_ignored_count - 1
        )
      } else if (prevStatus === 'SKIPPED') {
        summary.value.skipped_count = Math.max(
          0,
          summary.value.skipped_count - 1
        )
      } else if (prevStatus === 'ERROR') {
        summary.value.error_count = Math.max(
          0,
          (summary.value.error_count || 0) - 1
        )
      }

      if (nextStatus === 'NEW') {
        summary.value.new_count += 1
      } else if (nextStatus === 'MISMATCH') {
        summary.value.mismatch_count += 1
      } else if (nextStatus === 'VERIFIED_IGNORED') {
        summary.value.verified_ignored_count += 1
      } else if (nextStatus === 'SKIPPED') {
        summary.value.skipped_count += 1
      } else if (nextStatus === 'ERROR') {
        summary.value.error_count = (summary.value.error_count || 0) + 1
      }

      file.status = nextStatus
    }

    if (nextStatus === 'VERIFIED_IGNORED') {
      file.existing_size = file.size
      file.error = undefined
    } else if (nextStatus === 'ERROR') {
      file.error = errorMsg
    } else {
      file.error = undefined
    }
  }

  function updateSummaryCounts() {
    let news = 0
    let mismatches = 0
    let verified = 0
    let skipped = 0
    let errors = 0
    for (const f of scannedFiles.value) {
      if (f.status === 'NEW') news++
      else if (f.status === 'MISMATCH') mismatches++
      else if (f.status === 'VERIFIED_IGNORED') verified++
      else if (f.status === 'SKIPPED') skipped++
      else if (f.status === 'ERROR') errors++
    }
    summary.value.new_count = news
    summary.value.mismatch_count = mismatches
    summary.value.verified_ignored_count = verified
    summary.value.skipped_count = skipped
    summary.value.error_count = errors
  }

  function restoreAllSkippedInFiles(
    computeStatus: (file: ScannedFile) => FileClassification
  ) {
    // Replace the array instead of mutating elements in-place: scannedFiles is a
    // shallowRef, so only the array reference is tracked.
    scannedFiles.value = scannedFiles.value.map((f) => {
      if (f.status !== 'SKIPPED') return f
      return { ...f, status: computeStatus(f) }
    })
    rebuildScannedFileIndex(scannedFiles.value)
    updateSummaryCounts()
  }

  function resetCurrentFileBarTracking() {
    currentFileBarKey.value++
    prevProgressPath = ''
    prevProgressBytes = 0
  }

  function updateLiveSyncNotice(payload: SyncProgressPayload) {
    if (isCancellingSync.value || payload.total_files <= 0) return
    const base = `Syncing ${payload.current_file_index.toLocaleString()} / ${payload.total_files.toLocaleString()} files...`
    syncNotice.value =
      batchErrorCount > 0 ?
        `${base} (${batchErrorCount.toLocaleString()} failed)`
      : base
  }

  function resetForDeviceChange(
    nextDevice: DeviceInfo | null,
    prevId: string | null,
    manual: boolean
  ) {
    // Keep loaded scan results intact if the active device momentarily disconnects
    // and refreshes to null; clear only when switching to a different physical device.
    if (nextDevice === null) {
      return
    }
    const switchedToDifferentDevice =
      (lastLoadedDeviceId.value !== null &&
        nextDevice.id !== lastLoadedDeviceId.value) ||
      (prevId !== null && nextDevice.id !== prevId)
    if (!switchedToDifferentDevice) {
      return
    }

    scannedFiles.value = []
    scannedFileIndexByPath = new Map()
    scannedFileIndexByLowerPath = new Map()
    lastScannedBackupDir.value = null
    lastLoadedDeviceId.value = null
    summary.value = createEmptySummary()
    currentProgress.value = null
    syncError.value = null
    syncWarning.value = null
    partialScanWarning.value = null
    syncNotice.value =
      manual ?
        `Switched source device to "${nextDevice.name}". Run a scan to inspect its files.`
      : null
    options.onResetView()
    flushFilesVersionBump()
  }

  async function browseBackupDir() {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        defaultPath: backupPath.value,
        title: 'Select Local iPhone Backup Directory'
      })
      if (selected && typeof selected === 'string') {
        backupPath.value = selected
      }
    } catch (err: unknown) {
      console.error('Directory browse failed:', err)
    }
  }

  async function scanDevice(resume = false) {
    if (isScanning.value || isSyncing.value) return
    const selected = options.selectedDevice.value
    const cp = scanCheckpoint.value

    let targetDeviceId = selected?.id ?? ''
    let targetDeviceName = selected?.name ?? ''

    if (resume && cp) {
      if (cp.stage === 'in_progress') {
        if (!selected || selected.id !== cp.device_id) {
          alert(
            `Please connect and select "${cp.device_name || 'the original device'}" to resume its interrupted scan.`
          )
          return
        }
      } else {
        if (selected && selected.id !== cp.device_id) {
          alert(
            `Saved scan belongs to "${cp.device_name || cp.device_id}". Select that device or discard the saved scan.`
          )
          return
        }
        targetDeviceId = selected?.id ?? cp.device_id
        targetDeviceName = selected?.name ?? cp.device_name
      }
    } else {
      if (!selected) {
        alert(
          options.deviceCount.value > 0 ?
            'No iPhone was detected automatically. Connect and unlock your iPhone and click Refresh, or select a source device from the top bar first.'
          : 'Please connect your iPhone and click Refresh Devices first.'
        )
        return
      }
      if (
        selected.is_mass_storage &&
        !confirm(
          `"${selected.name}" was detected as a storage drive rather than an iPhone.\n\nAre you sure you want to scan this drive as the source device?`
        )
      ) {
        return
      }
      if (
        cp &&
        cp.stage === 'in_progress' &&
        cp.device_id === selected.id &&
        cp.files_count > 0 &&
        !confirm(
          `An interrupted scan with ${cp.files_count.toLocaleString()} files is saved for "${selected.name}".\n\nStart a fresh scan and discard the saved progress? (Click Cancel to keep it and use Resume Scan instead.)`
        )
      ) {
        return
      }
    }

    const trimmedBackupDir = backupPath.value.trim()
    if (!trimmedBackupDir) {
      alert('Please specify a backup directory.')
      return
    }

    const isBackupOnlyReload =
      resume && cp?.stage === 'device_scan_complete' && cp.device_id === targetDeviceId

    isScanning.value = true
    isCancellingScan.value = false
    scanProgress.value = {
      stage: isBackupOnlyReload ? 'indexing' : 'connecting',
      message:
        isBackupOnlyReload ?
          'Loading saved device scan and indexing local backup directory...'
        : resume ?
          `Resuming session with ${targetDeviceName}...`
        : `Opening session with ${targetDeviceName}...`,
      current: 0,
      total: 0,
      percent: isBackupOnlyReload ? 35 : 5
    }
    syncNotice.value = null
    syncWarning.value = null
    partialScanWarning.value = null
    syncError.value = null

    try {
      const result = await invoke<ScanResult>('scan_device', {
        deviceId: targetDeviceId,
        deviceName: targetDeviceName,
        backupDir: trimmedBackupDir,
        resume,
        keepDriveAwake: keepDriveAwake.value
      })
      scannedFiles.value = result.files
      lastScannedBackupDir.value = trimmedBackupDir
      lastLoadedDeviceId.value = targetDeviceId
      rebuildScannedFileIndex(result.files)
      options.onResetView()
      flushFilesVersionBump()
      summary.value = {
        ...result.summary,
        error_count: 0
      }
      options.onSyncListFromScan(result.skip_list)

      const warnings: string[] = []
      if (result.backup_dir_exists === false) {
        warnings.push(
          `Backup directory "${trimmedBackupDir}" does not exist yet (Total in Backup: 0). If your existing backup is in another folder or on an external drive, select it via Browse... before syncing.`
        )
      }
      if ((result.backup_read_errors ?? 0) > 0) {
        warnings.push(
          `${result.backup_read_errors?.toLocaleString()} item(s) in "${trimmedBackupDir}" could not be read during backup indexing; some backed-up files may appear as NEW.`
        )
      }
      if (result.scan_warnings && result.scan_warnings.length > 0) {
        warnings.push(...result.scan_warnings)
      }

      const prevCounts = loadDeviceCountMap(STORAGE_KEY_LAST_SCAN_COUNTS)
      const prevFolderCounts = loadDeviceCountMap(STORAGE_KEY_LAST_SCAN_FOLDERS)
      const localPrevFiles = prevCounts[targetDeviceId]
      const localPrevFolders = prevFolderCounts[targetDeviceId]

      // Prefer the persisted backend baseline when present so user-confirmed
      // downward baseline updates are not overridden by stale localStorage values.
      const hasBackendBaseline =
        result.previous_scan_files != null ||
        result.previous_scan_folders != null

      const effectivePrevFiles =
        hasBackendBaseline ?
          (result.previous_scan_files ?? 0)
        : typeof localPrevFiles === 'number' ? localPrevFiles
        : 0
      const effectivePrevFolders =
        hasBackendBaseline ?
          (result.previous_scan_folders ?? 0)
        : typeof localPrevFolders === 'number' ? localPrevFolders
        : 0

      const hasPrevDrop =
        effectivePrevFiles >= 500 &&
        result.files.length < effectivePrevFiles * 0.8
      const hasPrevFolderDrop =
        effectivePrevFolders >= 10 &&
        (result.folders_scanned ?? 0) > 0 &&
        (result.folders_scanned ?? 0) < effectivePrevFolders * 0.8
      const hasBackupMismatchDrop =
        !hasBackendBaseline &&
        result.summary.total_backup_files >= 500 &&
        result.files.length < result.summary.total_backup_files * 0.8
      const isPartialScan =
        Boolean(result.is_partial_scan) ||
        hasPrevDrop ||
        hasPrevFolderDrop ||
        hasBackupMismatchDrop

      if (isPartialScan) {
        const baselineParts: string[] = []
        if (hasPrevDrop) {
          baselineParts.push(
            `previous scan: ${effectivePrevFiles.toLocaleString()} files`
          )
        }
        if (hasPrevFolderDrop) {
          baselineParts.push(
            `previous folders: ${effectivePrevFolders.toLocaleString()}`
          )
        }
        if (hasBackupMismatchDrop) {
          baselineParts.push(
            `backup has ${result.summary.total_backup_files.toLocaleString()} files`
          )
        }
        const folderDetail =
          result.folders_scanned && result.folders_scanned > 0 ?
            ` across ${result.folders_scanned.toLocaleString()} folders`
          : ''
        const baselineDetail =
          baselineParts.length > 0 ? ` (${baselineParts.join(', ')})` : ''
        const confirmHint =
          result.files.length > 0 ?
            '\nIf you intentionally deleted older media from your iPhone and verified that all current files are shown, click "Confirm Full Scan" to save this count as your new baseline.'
          : ''
        partialScanWarning.value = {
          deviceId: targetDeviceId,
          deviceName: targetDeviceName,
          message: `Incomplete scan detected: only ${result.files.length.toLocaleString()} files${folderDetail} were discovered on "${targetDeviceName}"${baselineDetail}. Because iOS MTP / Windows WPD returned a partial folder list, missing folders may contain newly added or unbacked-up media, so this backup cannot be treated as complete.\nTo fix: Unplug the USB cable, keep your iPhone unlocked on the Home Screen (temporarily set Auto-Lock to Never), plug it back into a direct PC USB port, and run Scan iPhone again. Re-scanning without unplugging can keep reading a cached WPD/MTP session. If Windows File Explorer (Apple iPhone -> Internal Storage -> DCIM) still shows missing folders after replugging, restart your iPhone and reconnect.${confirmHint}`,
          filesCount: result.files.length,
          foldersScanned: result.folders_scanned ?? 0,
          dcimSubfolders: result.dcim_subfolders ?? 0,
          recoveredFilesCount: result.recovered_files?.length ?? 0
        }
      }

      if (!isPartialScan && result.files.length > 0) {
        saveDeviceCountEntry(
          STORAGE_KEY_LAST_SCAN_COUNTS,
          targetDeviceId,
          result.files.length
        )
        saveDeviceCountEntry(
          STORAGE_KEY_LAST_SCAN_FOLDERS,
          targetDeviceId,
          result.folders_scanned ?? 0
        )
      }

      syncWarning.value = warnings.length > 0 ? warnings.join('\n') : null

      const recoveredCount = result.recovered_files?.length ?? 0
      if (isPartialScan) {
        syncNotice.value =
          recoveredCount > 0 ?
            `Warning: ${recoveredCount} interrupted transfer(s) were cleaned up and will be re-synced.`
          : null
      } else {
        syncNotice.value = formatScanCompleteNotice(
          result.files.length,
          result.folders_scanned ?? 0,
          result.summary.new_count,
          result.summary.mismatch_count,
          recoveredCount
        )
      }
    } catch (err: unknown) {
      const msg = getErrorMessage(err, 'Scan failed')
      if (msg.toLowerCase().includes('cancel')) {
        syncNotice.value = 'Scan cancelled by user.'
      } else {
        syncError.value = msg
      }
    } finally {
      isScanning.value = false
      isCancellingScan.value = false
      scanProgress.value = null
      await refreshScanCheckpoint()
    }
  }

  async function confirmFullScan() {
    const warning = partialScanWarning.value
    if (!warning || isBusy.value || isConfirmingBaseline.value) return
    if (warning.filesCount <= 0) return

    isConfirmingBaseline.value = true
    syncError.value = null
    try {
      await invoke('confirm_scan_baseline', {
        deviceId: warning.deviceId,
        filesCount: warning.filesCount,
        foldersScanned: warning.foldersScanned,
        dcimSubfolders: warning.dcimSubfolders
      })
      saveDeviceCountEntry(
        STORAGE_KEY_LAST_SCAN_COUNTS,
        warning.deviceId,
        warning.filesCount
      )
      saveDeviceCountEntry(
        STORAGE_KEY_LAST_SCAN_FOLDERS,
        warning.deviceId,
        warning.foldersScanned
      )
      syncNotice.value = formatScanCompleteNotice(
        warning.filesCount,
        warning.foldersScanned,
        summary.value.new_count,
        summary.value.mismatch_count,
        warning.recoveredFilesCount,
        'Baseline updated.'
      )
      partialScanWarning.value = null
    } catch (err: unknown) {
      syncError.value = getErrorMessage(err, 'Failed to save scan baseline')
    } finally {
      isConfirmingBaseline.value = false
    }
  }

  async function resumeScan() {
    await scanDevice(true)
  }

  async function cancelScan() {
    if (!isScanning.value || isCancellingScan.value) return
    isCancellingScan.value = true
    try {
      await invoke('cancel_scan')
      syncNotice.value = 'Cancelling scan...'
    } catch (err: unknown) {
      console.error('Failed to cancel scan:', err)
      isCancellingScan.value = false
    }
  }

  function validateSyncPreconditions(confirmChangedDirMessage: string): {
    device: DeviceInfo
    backupDir: string
  } | null {
    const device = options.selectedDevice.value
    if (!device) {
      alert('No device selected')
      return null
    }
    const trimmedBackupDir = backupPath.value.trim()
    if (!trimmedBackupDir) {
      alert('Please specify a backup directory.')
      return null
    }
    if (
      lastScannedBackupDir.value !== null &&
      trimmedBackupDir !== lastScannedBackupDir.value &&
      !confirm(confirmChangedDirMessage)
    ) {
      return null
    }
    return { device, backupDir: trimmedBackupDir }
  }

  async function dispatchSync(
    device: DeviceInfo,
    trimmedBackupDir: string,
    files: ScannedFile[],
    initialNotice: string,
    fallbackError: string
  ) {
    isSyncing.value = true
    isCancellingSync.value = false
    currentProgress.value = null
    batchErrorCount = 0
    resetCurrentFileBarTracking()
    syncError.value = null
    syncWarning.value = null
    partialScanWarning.value = null
    syncNotice.value = initialNotice

    try {
      await invoke('start_sync', {
        deviceId: device.id,
        backupDir: trimmedBackupDir,
        files,
        keepDriveAwake: keepDriveAwake.value
      })
    } catch (err: unknown) {
      syncError.value = getErrorMessage(err, fallbackError)
      isSyncing.value = false
      isCancellingSync.value = false
      syncNotice.value = null
    }
  }

  async function startSync() {
    if (isSyncing.value || isScanning.value) return
    const validated = validateSyncPreconditions(
      'The backup directory changed since the last scan. Please re-scan to avoid skipping or misclassifying files.\n\nContinue syncing anyway?'
    )
    if (!validated) return

    const pending = scannedFiles.value.filter(
      (f) =>
        f.status === 'NEW' || f.status === 'MISMATCH' || f.status === 'ERROR'
    )
    if (pending.length === 0) {
      alert(
        'No pending files to sync! All files are already backed up or skipped.'
      )
      return
    }

    await dispatchSync(
      validated.device,
      validated.backupDir,
      pending,
      `Starting sync of ${pending.length} files...`,
      'Sync failed to start'
    )
  }

  async function syncThisFile(file: ScannedFile) {
    if (isSyncing.value) {
      alert(
        'A synchronization is currently active. Please wait or stop the current sync first.'
      )
      return
    }
    if (isScanning.value) {
      alert('A scan is currently in progress. Please wait for it to finish.')
      return
    }
    const validated = validateSyncPreconditions(
      'The backup directory changed since the last scan. Re-scanning is recommended first.\n\nContinue syncing this file anyway?'
    )
    if (!validated) return

    const singleFile: ScannedFile = {
      ...file,
      status:
        file.status === 'VERIFIED_IGNORED' || file.status === 'SKIPPED' ?
          'NEW'
        : file.status
    }

    await dispatchSync(
      validated.device,
      validated.backupDir,
      [singleFile],
      `Syncing "${file.filename}"...`,
      'Failed to start file sync'
    )
  }

  async function skipCurrentFile() {
    if (!isSyncing.value) return
    try {
      await invoke('skip_current_file')
      syncNotice.value = 'Skipping current file...'
    } catch (err: unknown) {
      console.error('Failed to skip current file:', err)
    }
  }

  async function cancelSync() {
    if (!isSyncing.value || isCancellingSync.value) return
    isCancellingSync.value = true
    syncNotice.value = 'Stopping synchronization...'
    try {
      await invoke('cancel_sync')
    } catch (err: unknown) {
      console.error('Failed to cancel sync:', err)
      isCancellingSync.value = false
      isSyncing.value = false
    }
  }

  let unlistenProgress: UnlistenFn | null = null
  let unlistenScan: UnlistenFn | null = null
  let isDisposed = false

  async function initListeners() {
    const stopScanListener = await listen<ScanProgressPayload>(
      'scan-progress',
      (event) => {
        if (isScanning.value) {
          scanProgress.value = event.payload
        }
      }
    )
    if (isDisposed) {
      stopScanListener()
      return
    }
    unlistenScan = stopScanListener

    const stopProgressListener = await listen<SyncProgressPayload>(
      'sync-progress',
      (event) => {
        currentProgress.value = event.payload

        if (event.payload.status === 'copying') {
          if (
            event.payload.relative_path !== prevProgressPath ||
            event.payload.bytes_copied < prevProgressBytes
          ) {
            currentFileBarKey.value++
          }
          prevProgressPath = event.payload.relative_path
          prevProgressBytes = event.payload.bytes_copied
          if (!isCancellingSync.value) {
            isSyncing.value = true
          }
          updateLiveSyncNotice(event.payload)
        } else if (event.payload.status === 'completed') {
          const f = findScannedFile(event.payload.relative_path)
          if (f) {
            transitionFileStatus(f, 'VERIFIED_IGNORED')
            scheduleFilesVersionBump()
          }
          updateLiveSyncNotice(event.payload)
        } else if (event.payload.status === 'skipped') {
          currentFileBarKey.value++
          prevProgressBytes = 0
          const f = findScannedFile(event.payload.relative_path)
          if (f) {
            transitionFileStatus(f, 'SKIPPED')
            options.onAppendSkipEntry(event.payload.relative_path)
            scheduleFilesVersionBump()
          }
          updateLiveSyncNotice(event.payload)
        } else if (event.payload.status === 'error') {
          currentFileBarKey.value++
          prevProgressBytes = 0
          batchErrorCount++
          const f = findScannedFile(event.payload.relative_path)
          if (f) {
            transitionFileStatus(f, 'ERROR', event.payload.error)
            scheduleFilesVersionBump()
          }
          if (event.payload.error) {
            syncError.value = event.payload.error
          }
          updateLiveSyncNotice(event.payload)
        } else if (event.payload.status === 'aborted') {
          isSyncing.value = false
          isCancellingSync.value = false
          resetCurrentFileBarTracking()
          flushFilesVersionBump()
          const abortErr = event.payload.error
          if (abortErr && !abortErr.toLowerCase().includes('stopped by user')) {
            syncError.value = abortErr
            syncNotice.value =
              abortErr.toLowerCase().includes('resume') ?
                'Synchronization paused. Incomplete temporary files were cleaned up; click Start Sync to resume.'
              : 'Synchronization aborted due to an error. Incomplete files were removed.'
          } else {
            syncNotice.value =
              'Sync stopped by user. Incomplete files were removed.'
          }
        } else if (event.payload.status === 'finished') {
          isSyncing.value = false
          isCancellingSync.value = false
          resetCurrentFileBarTracking()
          flushFilesVersionBump()
          const errorCount = summary.value.error_count || 0
          if (errorCount > 0) {
            syncNotice.value = `Synchronization finished with ${errorCount} error(s). Right-click failed files to retry or skip.`
          } else {
            syncNotice.value =
              'Synchronization complete! All files backed up successfully.'
            syncError.value = null
          }
        }
      }
    )

    if (isDisposed) {
      stopProgressListener()
      return
    }
    unlistenProgress = stopProgressListener
  }

  function cleanupListeners() {
    isDisposed = true
    if (versionBumpTimer !== null) {
      clearTimeout(versionBumpTimer)
      versionBumpTimer = null
    }
    if (unlistenProgress) {
      unlistenProgress()
    }
    if (unlistenScan) {
      unlistenScan()
    }
  }

  return {
    backupPath,
    keepDriveAwake,
    checkpointBanner,
    isScanning,
    isCancellingScan,
    scanProgress,
    scannedFiles,
    filesVersion,
    summary,
    isSyncing,
    isCancellingSync,
    currentProgress,
    currentFileBarKey,
    syncError,
    syncWarning,
    partialScanWarning,
    isConfirmingBaseline,
    syncNotice,
    isBusy,
    findScannedFile,
    transitionFileStatus,
    restoreAllSkippedInFiles,
    flushFilesVersionBump,
    flushPendingVersionBump,
    resetForDeviceChange,
    refreshScanCheckpoint,
    discardScanCheckpoint,
    confirmFullScan,
    browseBackupDir,
    scanDevice,
    resumeScan,
    cancelScan,
    startSync,
    syncThisFile,
    skipCurrentFile,
    cancelSync,
    initListeners,
    cleanupListeners
  }
}
