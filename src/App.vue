<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { getVersion } from '@tauri-apps/api/app'
import AppHeader from './components/AppHeader.vue'
import ControlBar from './components/ControlBar.vue'
import FileContextMenu from './components/FileContextMenu.vue'
import FilesTable from './components/FilesTable.vue'
import MetricsGrid from './components/MetricsGrid.vue'
import ScanProgressCard from './components/ScanProgressCard.vue'
import SkipListTable from './components/SkipListTable.vue'
import StatusBanners from './components/StatusBanners.vue'
import SyncProgressCard from './components/SyncProgressCard.vue'
import { useBackupSync } from './composables/useBackupSync'
import { useDevices } from './composables/useDevices'
import { useSkipList } from './composables/useSkipList'
import type { DeviceInfo, ScannedFile, TabType } from './types'

const appVersion = ref<string>('')
const activeTab = ref<TabType>('pending')
const searchQuery = ref('')
const filesTableRef = ref<InstanceType<typeof FilesTable> | null>(null)

// Reactive busy flag shared across composables without initialization-order coupling
const isOperationBusy = ref(false)
let handleDeviceChangeSideEffects: (
  nextDevice: DeviceInfo | null,
  prevId: string | null,
  manual: boolean
) => void = () => {}
let handleDeviceError: (message: string) => void = () => {}

const {
  devices,
  selectedDevice,
  isRefreshingDevices,
  appleDevices,
  otherPortableDevices,
  massStorageDevices,
  isSelectedAppleDevice,
  noIphonePlaceholderLabel,
  selectDeviceById,
  refreshDevices
} = useDevices({
  isBusy: isOperationBusy,
  onDeviceChanged: (nextDevice, prevId, manual) => {
    handleDeviceChangeSideEffects(nextDevice, prevId, manual)
  },
  onError: (msg) => {
    handleDeviceError(msg)
  }
})

const deviceCount = computed(() => devices.value.length)

let syncSkipListFromScan: (list: string[]) => void = () => {}
let appendSkipEntry: (path: string) => void = () => {}

const {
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
} = useBackupSync({
  selectedDevice,
  deviceCount,
  isSelectedAppleDevice,
  onResetView: () => {
    activeTab.value = 'pending'
    filesTableRef.value?.resetScroll()
  },
  onSyncListFromScan: (list) => {
    syncSkipListFromScan(list)
  },
  onAppendSkipEntry: (relativePath) => {
    appendSkipEntry(relativePath)
  }
})

watch(
  isBusy,
  (val) => {
    isOperationBusy.value = val
  },
  { immediate: true }
)

handleDeviceChangeSideEffects = resetForDeviceChange
handleDeviceError = (msg) => {
  syncError.value = msg
}

const {
  skipList,
  isInSkipList,
  appendSkipEntryLocally,
  refreshSkipList,
  addToSkipList,
  removeFromSkipList,
  clearAllSkipList
} = useSkipList({
  isBusy,
  findScannedFile,
  transitionFileStatus,
  restoreAllSkippedInFiles,
  onFlushFiles: flushFilesVersionBump,
  onClearErrorIfNoErrors: () => {
    if ((summary.value.error_count || 0) === 0) {
      syncError.value = null
    }
  },
  onNotice: (msg) => {
    syncNotice.value = msg
  },
  onError: (msg) => {
    syncError.value = msg
  }
})

syncSkipListFromScan = (list) => {
  skipList.value = list
}
appendSkipEntry = appendSkipEntryLocally

// Computed UI labels & metrics
const pendingCount = computed(
  () =>
    summary.value.new_count +
    summary.value.mismatch_count +
    (summary.value.error_count || 0)
)

const scanButtonLabel = computed(() => {
  if (isScanning.value) {
    return scanProgress.value && scanProgress.value.current > 0 ?
        `Scanning (${scanProgress.value.current.toLocaleString()})...`
      : 'Scanning...'
  }
  if (selectedDevice.value && !isSelectedAppleDevice.value) {
    return 'Scan Device'
  }
  return 'Scan iPhone'
})

watch(
  () => summary.value.error_count,
  (count) => {
    if ((count || 0) === 0 && activeTab.value === 'errors') {
      activeTab.value = 'pending'
    }
  }
)

watch([activeTab, searchQuery], () => {
  filesTableRef.value?.resetScroll()
  flushPendingVersionBump()
})

const filteredFiles = computed(() => {
  void filesVersion.value
  let list = scannedFiles.value

  if (activeTab.value === 'pending') {
    list = list.filter(
      (f) =>
        f.status === 'NEW' || f.status === 'MISMATCH' || f.status === 'ERROR'
    )
  } else if (activeTab.value === 'new') {
    list = list.filter((f) => f.status === 'NEW')
  } else if (activeTab.value === 'mismatch') {
    list = list.filter((f) => f.status === 'MISMATCH')
  } else if (activeTab.value === 'errors') {
    list = list.filter((f) => f.status === 'ERROR')
  } else if (activeTab.value === 'skiplist') {
    list = list.filter((f) => f.status === 'SKIPPED')
  }

  if (searchQuery.value.trim()) {
    const q = searchQuery.value.toLowerCase().trim()
    list = list.filter(
      (f) =>
        f.filename.toLowerCase().includes(q) ||
        f.relative_path.toLowerCase().includes(q) ||
        f.target_relative_path.toLowerCase().includes(q)
    )
  }

  return list
})

// Row Context Menu state
const contextMenuVisible = ref(false)
const contextMenuX = ref(0)
const contextMenuY = ref(0)
const contextMenuFile = ref<ScannedFile | null>(null)

function openRowContextMenu(e: MouseEvent, file: ScannedFile) {
  contextMenuFile.value = file
  const menuWidth = 220
  const menuHeight = 120
  const x = Math.min(e.clientX, window.innerWidth - menuWidth - 10)
  const y = Math.min(e.clientY, window.innerHeight - menuHeight - 10)
  contextMenuX.value = Math.max(10, x)
  contextMenuY.value = Math.max(10, y)
  contextMenuVisible.value = true
}

function closeContextMenu() {
  contextMenuVisible.value = false
  contextMenuFile.value = null
}

async function handleContextSyncFile(file: ScannedFile) {
  closeContextMenu()
  await syncThisFile(file)
}

async function handleContextToggleSkip(file: ScannedFile) {
  closeContextMenu()
  if (isBusy.value) return
  if (isInSkipList(file.relative_path) || file.status === 'SKIPPED') {
    await removeFromSkipList(file.relative_path)
  } else {
    await addToSkipList(file.relative_path)
  }
}

// Keyboard & Global Window Listeners
function handleKeyDown(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    closeContextMenu()
    return
  }
  if (e.ctrlKey || e.metaKey || e.altKey || e.repeat) {
    return
  }
  if (e.key.toLowerCase() === 's') {
    const target = e.target as HTMLElement | null
    if (
      target &&
      (target.tagName === 'INPUT' ||
        target.tagName === 'TEXTAREA' ||
        target.tagName === 'SELECT' ||
        target.isContentEditable)
    ) {
      return
    }
    if (isSyncing.value && !isCancellingSync.value) {
      e.preventDefault()
      skipCurrentFile()
    }
  }
}

function handleGlobalContextMenu(e: MouseEvent) {
  e.preventDefault()
}

onMounted(async () => {
  window.addEventListener('contextmenu', handleGlobalContextMenu)
  window.addEventListener('click', closeContextMenu)
  window.addEventListener('scroll', closeContextMenu, true)
  window.addEventListener('blur', closeContextMenu)
  window.addEventListener('resize', closeContextMenu)
  window.addEventListener('keydown', handleKeyDown)

  await initListeners()

  try {
    appVersion.value = await getVersion()
  } catch (err: unknown) {
    console.warn('Failed to load app version:', err)
  }

  await refreshDevices()
  await refreshSkipList()
  await refreshScanCheckpoint()
})

onUnmounted(() => {
  window.removeEventListener('contextmenu', handleGlobalContextMenu)
  window.removeEventListener('click', closeContextMenu)
  window.removeEventListener('scroll', closeContextMenu, true)
  window.removeEventListener('blur', closeContextMenu)
  window.removeEventListener('resize', closeContextMenu)
  window.removeEventListener('keydown', handleKeyDown)
  cleanupListeners()
})
</script>

<template>
  <div class="app-shell">
    <AppHeader
      :app-version="appVersion"
      :devices="devices"
      :selected-device="selectedDevice"
      :apple-devices="appleDevices"
      :other-portable-devices="otherPortableDevices"
      :mass-storage-devices="massStorageDevices"
      :is-selected-apple-device="isSelectedAppleDevice"
      :is-refreshing-devices="isRefreshingDevices"
      :is-busy="isBusy"
      :no-iphone-placeholder-label="noIphonePlaceholderLabel"
      @select-device="selectDeviceById"
      @refresh="refreshDevices" />

    <main class="main-container">
      <ControlBar
        v-model:backup-path="backupPath"
        v-model:keep-drive-awake="keepDriveAwake"
        :has-selected-device="selectedDevice !== null"
        :is-scanning="isScanning"
        :is-cancelling-scan="isCancellingScan"
        :is-syncing="isSyncing"
        :is-cancelling-sync="isCancellingSync"
        :pending-count="pendingCount"
        :scan-button-label="scanButtonLabel"
        @browse="browseBackupDir"
        @scan="scanDevice(false)"
        @cancel-scan="cancelScan"
        @start-sync="startSync"
        @skip-current="skipCurrentFile"
        @cancel-sync="cancelSync" />

      <ScanProgressCard
        v-if="isScanning"
        :scan-progress="scanProgress"
        :is-cancelling-scan="isCancellingScan"
        :is-selected-apple-device="isSelectedAppleDevice"
        @cancel-scan="cancelScan" />

      <StatusBanners
        :selected-device="selectedDevice"
        :checkpoint-banner="checkpointBanner"
        :partial-scan-warning="partialScanWarning"
        :is-busy="isBusy"
        :is-confirming-baseline="isConfirmingBaseline"
        :sync-error="syncError"
        :sync-warning="syncWarning"
        :sync-notice="syncNotice"
        @resume-scan="resumeScan"
        @discard-checkpoint="discardScanCheckpoint"
        @confirm-full-scan="confirmFullScan" />

      <SyncProgressCard
        v-if="
          currentProgress &&
          (isSyncing || currentProgress.status === 'completed')
        "
        :progress="currentProgress"
        :current-file-bar-key="currentFileBarKey" />

      <MetricsGrid
        :summary="summary"
        :active-tab="activeTab"
        @select-tab="activeTab = $event" />

      <!-- Interactive Tabs & File Table -->
      <section class="table-section">
        <div class="tab-toolbar">
          <div class="tabs-list">
            <button
              class="tab-btn"
              :class="{ active: activeTab === 'pending' }"
              @click="activeTab = 'pending'">
              All Pending
              <span class="tab-badge green">{{ pendingCount }}</span>
            </button>

            <button
              class="tab-btn"
              :class="{ active: activeTab === 'new' }"
              @click="activeTab = 'new'">
              New Files
              <span class="tab-badge">{{ summary.new_count }}</span>
            </button>

            <button
              class="tab-btn"
              :class="{ active: activeTab === 'mismatch' }"
              @click="activeTab = 'mismatch'">
              Size Mismatch (_new)
              <span class="tab-badge amber">{{ summary.mismatch_count }}</span>
            </button>

            <button
              v-if="(summary.error_count || 0) > 0"
              class="tab-btn"
              :class="{ active: activeTab === 'errors' }"
              @click="activeTab = 'errors'">
              Failed
              <span class="tab-badge rose">{{ summary.error_count }}</span>
            </button>

            <button
              class="tab-btn"
              :class="{ active: activeTab === 'skiplist' }"
              @click="activeTab = 'skiplist'">
              Skip List
              <span class="tab-badge rose">{{ skipList.length }}</span>
            </button>

            <button
              class="tab-btn"
              :class="{ active: activeTab === 'all' }"
              @click="activeTab = 'all'">
              All Files
              <span class="tab-badge">{{ scannedFiles.length }}</span>
            </button>
          </div>

          <div class="search-box">
            <svg
              viewBox="0 0 24 24"
              width="14"
              height="14"
              stroke="currentColor"
              stroke-width="2"
              fill="none">
              <circle cx="11" cy="11" r="8"></circle>
              <line x1="21" y1="21" x2="16.65" y2="16.65"></line>
            </svg>
            <input
              v-model="searchQuery"
              type="text"
              placeholder="Filter by filename or path..."
              class="search-input" />
          </div>
        </div>

        <SkipListTable
          v-if="activeTab === 'skiplist'"
          :skip-list="skipList"
          :search-query="searchQuery"
          :is-busy="isBusy"
          @remove="removeFromSkipList"
          @clear-all="clearAllSkipList" />

        <FilesTable
          v-else
          ref="filesTableRef"
          :files="filteredFiles"
          :has-scanned-files="scannedFiles.length > 0"
          :selected-device="selectedDevice"
          :device-count="deviceCount"
          :is-selected-apple-device="isSelectedAppleDevice"
          :scan-button-label="scanButtonLabel"
          :context-menu-file-id="
            contextMenuVisible ? (contextMenuFile?.object_id ?? null) : null
          "
          @row-contextmenu="openRowContextMenu" />
      </section>
    </main>

    <FileContextMenu
      :visible="contextMenuVisible"
      :x="contextMenuX"
      :y="contextMenuY"
      :file="contextMenuFile"
      :is-busy="isBusy"
      :is-skipped="
        contextMenuFile !== null &&
        (isInSkipList(contextMenuFile.relative_path) ||
          contextMenuFile.status === 'SKIPPED')
      "
      @sync-file="handleContextSyncFile"
      @toggle-skip="handleContextToggleSkip" />
  </div>
</template>

<style scoped>
.app-shell {
  display: flex;
  flex-direction: column;
  height: 100vh;
  max-height: 100vh;
  width: 100%;
  max-width: 100%;
  background-color: #0f1117;
  color: #e2e8f0;
  font-family:
    -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, 'Helvetica Neue',
    Arial, sans-serif;
  overflow: hidden;
  overflow-x: hidden;
  user-select: none;
}

.main-container {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 14px 24px;
  gap: 12px;
  overflow: hidden;
  overflow-x: hidden;
}

.table-section {
  flex: 1;
  min-height: 0;
  background: #161922;
  border: 1px solid #232838;
  border-radius: 12px;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.tab-toolbar {
  flex-shrink: 0;
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 8px 16px;
  border-bottom: 1px solid #232838;
  background: #191c26;
  gap: 12px;
}

.tabs-list {
  display: flex;
  gap: 6px;
}

.tab-btn {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 12px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: #94a3b8;
  font-size: 0.8rem;
  font-weight: 500;
  cursor: pointer;
}

.tab-btn:hover {
  color: #f1f5f9;
  background: #202433;
}

.tab-btn.active {
  background: #242938;
  color: #38bdf8;
  border-color: #333a4f;
  font-weight: 600;
}

.tab-badge {
  font-size: 0.7rem;
  padding: 1px 6px;
  border-radius: 10px;
  background: #2d3448;
  color: #cbd5e1;
}

.tab-badge.green {
  background: rgba(16, 185, 129, 0.2);
  color: #34d399;
}
.tab-badge.amber {
  background: rgba(245, 158, 11, 0.2);
  color: #fbbf24;
}
.tab-badge.rose {
  background: rgba(244, 63, 94, 0.2);
  color: #fb7185;
}

.search-box {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 10px;
  background: #0f1117;
  border: 1px solid #2d3448;
  border-radius: 6px;
  width: 240px;
  color: #94a3b8;
}

.search-input {
  border: none;
  background: transparent;
  color: #f8fafc;
  font-size: 0.8rem;
  width: 100%;
  outline: none;
}
</style>
