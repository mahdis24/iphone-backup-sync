<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import type { DeviceInfo, ScannedFile } from '../types'
import { formatBytes } from '../utils/format'

const ROW_HEIGHT = 44
const OVERSCAN_ROWS = 12

const props = defineProps<{
  files: ScannedFile[]
  hasScannedFiles: boolean
  selectedDevice: DeviceInfo | null
  deviceCount: number
  isSelectedAppleDevice: boolean
  scanButtonLabel: string
  contextMenuFileId: string | null
}>()

const emit = defineEmits<{
  (e: 'row-contextmenu', event: MouseEvent, file: ScannedFile): void
}>()

const tableContainerRef = ref<HTMLElement | null>(null)
const tableScrollTop = ref(0)
const tableViewportHeight = ref(600)
let tableResizeObserver: ResizeObserver | null = null

function handleTableScroll() {
  if (tableContainerRef.value) {
    tableScrollTop.value = tableContainerRef.value.scrollTop
  }
}

function resetScroll() {
  tableScrollTop.value = 0
  if (tableContainerRef.value) {
    tableContainerRef.value.scrollTop = 0
  }
}

watch(tableContainerRef, (el) => {
  if (tableResizeObserver) {
    tableResizeObserver.disconnect()
    tableResizeObserver = null
  }
  if (el) {
    tableViewportHeight.value = el.clientHeight || 600
    tableResizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        if (entry.contentRect.height > 0) {
          tableViewportHeight.value = entry.contentRect.height
        }
      }
    })
    tableResizeObserver.observe(el)
  }
})

onUnmounted(() => {
  if (tableResizeObserver) {
    tableResizeObserver.disconnect()
    tableResizeObserver = null
  }
})

const visibleRange = computed(() => {
  const total = props.files.length
  if (total === 0) {
    return { start: 0, end: 0, topSpacer: 0, bottomSpacer: 0 }
  }
  const maxScrollTop = Math.max(
    0,
    total * ROW_HEIGHT - tableViewportHeight.value
  )
  const clampedScroll = Math.min(tableScrollTop.value, maxScrollTop)
  const start = Math.max(
    0,
    Math.floor(clampedScroll / ROW_HEIGHT) - OVERSCAN_ROWS
  )
  const visibleCount =
    Math.ceil(tableViewportHeight.value / ROW_HEIGHT) + OVERSCAN_ROWS * 2
  const end = Math.min(total, start + visibleCount)
  return {
    start,
    end,
    topSpacer: start * ROW_HEIGHT,
    bottomSpacer: (total - end) * ROW_HEIGHT
  }
})

const visibleFiles = computed(() => {
  const { start, end } = visibleRange.value
  return props.files.slice(start, end)
})

defineExpose({ resetScroll })
</script>

<template>
  <div
    ref="tableContainerRef"
    class="table-container"
    @scroll.passive="handleTableScroll">
    <div v-if="!hasScannedFiles" class="empty-state">
      <svg
        viewBox="0 0 24 24"
        width="48"
        height="48"
        stroke="currentColor"
        stroke-width="1.5"
        fill="none">
        <rect x="5" y="2" width="14" height="20" rx="3" ry="3"></rect>
        <line x1="12" y1="18" x2="12" y2="18.01"></line>
      </svg>
      <h3>
        {{
          selectedDevice ? 'Ready to Scan'
          : deviceCount > 0 ? 'No iPhone Detected'
          : 'No Device Detected'
        }}
      </h3>
      <p v-if="selectedDevice && selectedDevice.is_mass_storage">
        <strong>{{ selectedDevice.name }}</strong> is a storage drive. Select
        your iPhone in the <strong>Source</strong> menu above, or click
        <strong>{{ scanButtonLabel }}</strong> to inspect this drive.
      </p>
      <p v-else-if="selectedDevice && !isSelectedAppleDevice">
        Selected device: <strong>{{ selectedDevice.name }}</strong
        >. Click <strong>{{ scanButtonLabel }}</strong> above to inspect media.
      </p>
      <p v-else-if="selectedDevice">
        Click <strong>{{ scanButtonLabel }}</strong> above to inspect and
        classify media.
      </p>
      <p v-else-if="deviceCount > 0">
        Found {{ deviceCount }} other WPD
        {{ deviceCount === 1 ? 'device' : 'devices' }} (such as external
        drives), which were not auto-selected. Connect and unlock your iPhone
        and click <strong>Refresh</strong>, or choose a device manually from the
        <strong>Source</strong> menu above.
      </p>
      <p v-else>
        Connect your iPhone via USB and unlock it. If not detected, ensure Apple
        Mobile Device Support is installed (via iTunes or the Apple Devices
        app).
      </p>
    </div>

    <div v-else-if="files.length === 0" class="empty-state">
      <svg
        viewBox="0 0 24 24"
        width="40"
        height="40"
        stroke="currentColor"
        stroke-width="1.5"
        fill="none">
        <circle cx="11" cy="11" r="8"></circle>
        <line x1="21" y1="21" x2="16.65" y2="16.65"></line>
      </svg>
      <p>No files matched your filter criteria.</p>
    </div>

    <table v-else class="data-table">
      <thead>
        <tr>
          <th style="width: 64px">#</th>
          <th style="width: 200px">Filename</th>
          <th>Path on iPhone</th>
          <th style="width: 100px">Size</th>
          <th style="width: 240px">Target Path in Backup</th>
          <th style="width: 130px; text-align: center">Status</th>
        </tr>
      </thead>
      <tbody>
        <tr v-if="visibleRange.topSpacer > 0" class="virtual-spacer">
          <td
            colspan="6"
            :style="{
              height: `${visibleRange.topSpacer}px`,
              padding: 0,
              border: 0
            }"></td>
        </tr>
        <tr
          v-for="(file, idx) in visibleFiles"
          :key="file.object_id"
          class="data-row"
          :class="{
            'row-new': file.status === 'NEW',
            'row-mismatch': file.status === 'MISMATCH',
            'row-skipped': file.status === 'SKIPPED',
            'row-error': file.status === 'ERROR',
            'row-context-active': contextMenuFileId === file.object_id
          }"
          @contextmenu.prevent.stop="emit('row-contextmenu', $event, file)">
          <td class="col-idx">{{ visibleRange.start + idx + 1 }}</td>
          <td class="col-name font-semibold" :title="file.filename">
            <span class="file-ext-icon">{{
              file.filename.split('.').pop()?.toUpperCase()
            }}</span>
            <span class="col-text-truncate">{{ file.filename }}</span>
          </td>
          <td class="col-path font-mono text-muted" :title="file.relative_path">
            <span class="col-text-truncate">{{ file.relative_path }}</span>
          </td>
          <td class="col-size">
            <div>{{ formatBytes(file.size) }}</div>
            <div
              v-if="file.existing_size != null && file.status === 'MISMATCH'"
              class="existing-sub">
              was {{ formatBytes(file.existing_size) }}
            </div>
          </td>
          <td class="col-target font-mono" :title="file.target_relative_path">
            <span
              class="col-text-truncate"
              :class="{ 'text-amber': file.status === 'MISMATCH' }">
              {{ file.target_relative_path }}
            </span>
          </td>
          <td class="col-status text-center">
            <span
              class="status-badge"
              :class="file.status.toLowerCase()"
              :title="file.error || undefined">
              {{ file.status === 'MISMATCH' ? 'MISMATCH (_new)' : file.status }}
            </span>
            <div v-if="file.error" class="file-error-sub" :title="file.error">
              {{ file.error }}
            </div>
          </td>
        </tr>
        <tr v-if="visibleRange.bottomSpacer > 0" class="virtual-spacer">
          <td
            colspan="6"
            :style="{
              height: `${visibleRange.bottomSpacer}px`,
              padding: 0,
              border: 0
            }"></td>
        </tr>
      </tbody>
    </table>
  </div>
</template>

<style scoped>
.data-table tbody tr.data-row {
  height: 44px;
}

.data-table tbody tr.data-row td {
  height: 44px;
  padding: 0 12px;
  box-sizing: border-box;
  vertical-align: middle;
}

.data-table tbody tr.virtual-spacer:hover {
  background: transparent;
}

.row-new {
  background: rgba(16, 185, 129, 0.03);
}

.row-mismatch {
  background: rgba(245, 158, 11, 0.03);
}

.row-skipped {
  opacity: 0.6;
}

.row-error {
  background: rgba(239, 68, 68, 0.06);
}

.row-context-active {
  background: #232a3d !important;
  outline: 1px solid #3b82f6;
}

.col-name {
  color: #f8fafc;
  display: flex;
  align-items: center;
  gap: 6px;
}

.file-ext-icon {
  font-size: 0.65rem;
  font-weight: 700;
  padding: 1px 4px;
  border-radius: 3px;
  background: #2d3448;
  color: #94a3b8;
}

.existing-sub {
  font-size: 0.7rem;
  color: #f59e0b;
}

.status-badge {
  display: inline-block;
  padding: 2px 8px;
  border-radius: 12px;
  font-size: 0.7rem;
  font-weight: 600;
}

.status-badge.new {
  background: rgba(16, 185, 129, 0.15);
  color: #34d399;
  border: 1px solid rgba(16, 185, 129, 0.3);
}

.status-badge.mismatch {
  background: rgba(245, 158, 11, 0.15);
  color: #fbbf24;
  border: 1px solid rgba(245, 158, 11, 0.3);
}

.status-badge.verified_ignored {
  background: rgba(100, 116, 139, 0.15);
  color: #94a3b8;
  border: 1px solid rgba(100, 116, 139, 0.3);
}

.status-badge.skipped {
  background: rgba(244, 63, 94, 0.15);
  color: #fb7185;
  border: 1px solid rgba(244, 63, 94, 0.3);
}

.status-badge.error {
  background: rgba(239, 68, 68, 0.15);
  color: #f87171;
  border: 1px solid rgba(239, 68, 68, 0.3);
}

.file-error-sub {
  font-size: 0.65rem;
  color: #f87171;
  margin-top: 2px;
  max-width: 140px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
