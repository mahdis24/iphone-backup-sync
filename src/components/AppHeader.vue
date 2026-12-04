<script setup lang="ts">
import type { DeviceInfo } from '../types'
import { formatDeviceOptionLabel } from '../utils/format'

defineProps<{
  appVersion: string
  devices: DeviceInfo[]
  selectedDevice: DeviceInfo | null
  appleDevices: DeviceInfo[]
  otherPortableDevices: DeviceInfo[]
  massStorageDevices: DeviceInfo[]
  isSelectedAppleDevice: boolean
  isRefreshingDevices: boolean
  isBusy: boolean
  noIphonePlaceholderLabel: string
}>()

const emit = defineEmits<{
  (e: 'select-device', deviceId: string): void
  (e: 'refresh'): void
}>()

function onDeviceChange(event: Event) {
  const selectEl = event.target as HTMLSelectElement | null
  emit('select-device', selectEl?.value ?? '')
}
</script>

<template>
  <header class="topbar">
    <div class="brand">
      <div class="brand-icon">
        <svg
          viewBox="0 0 24 24"
          width="22"
          height="22"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <rect x="5" y="2" width="14" height="20" rx="3" ry="3"></rect>
          <line x1="12" y1="18" x2="12" y2="18.01"></line>
        </svg>
      </div>
      <div>
        <div class="brand-title-row">
          <h1 class="brand-title">iPhone Backup Sync</h1>
          <span
            v-if="appVersion"
            class="version-badge"
            :title="`Version ${appVersion}`">
            v{{ appVersion }}
          </span>
        </div>
        <p class="brand-sub">WPD / MTP Direct Media Synchronizer</p>
      </div>
    </div>

    <!-- Device Connection & Source Selector -->
    <div class="device-panel">
      <div
        v-if="devices.length === 0"
        class="device-badge"
        :class="{
          searching: isRefreshingDevices
        }">
        <span class="status-indicator" aria-hidden="true"></span>
        <span v-if="isRefreshingDevices" class="device-name">
          Scanning for devices...
        </span>
        <span v-else class="device-name not-connected">
          No Device Detected
        </span>
      </div>

      <div
        v-else
        class="device-selector-group"
        :class="{
          connected: selectedDevice && isSelectedAppleDevice,
          warning: selectedDevice && !isSelectedAppleDevice,
          searching: isRefreshingDevices
        }">
        <span class="status-indicator" aria-hidden="true"></span>
        <label for="source-device-select" class="device-select-label">
          Source
        </label>
        <select
          id="source-device-select"
          name="sourceDevice"
          class="device-select"
          :value="selectedDevice?.id ?? ''"
          :disabled="isRefreshingDevices || isBusy"
          @change="onDeviceChange">
          <option v-if="!selectedDevice" value="" disabled>
            {{ noIphonePlaceholderLabel }}
          </option>
          <optgroup
            v-if="appleDevices.length > 0"
            label="iPhone &amp; Apple Devices">
            <option v-for="dev in appleDevices" :key="dev.id" :value="dev.id">
              {{ formatDeviceOptionLabel(dev) }}
            </option>
          </optgroup>
          <optgroup
            v-if="otherPortableDevices.length > 0"
            label="Other Portable Devices (MTP / PTP)">
            <option
              v-for="dev in otherPortableDevices"
              :key="dev.id"
              :value="dev.id">
              {{ formatDeviceOptionLabel(dev) }}
            </option>
          </optgroup>
          <optgroup
            v-if="massStorageDevices.length > 0"
            label="External Drives / Storage Volumes">
            <option
              v-for="dev in massStorageDevices"
              :key="dev.id"
              :value="dev.id">
              {{ formatDeviceOptionLabel(dev) }}
            </option>
          </optgroup>
        </select>
      </div>

      <button
        type="button"
        class="btn btn-secondary btn-icon"
        title="Refresh Connected Devices"
        :disabled="isRefreshingDevices || isBusy"
        @click="emit('refresh')">
        <svg
          aria-hidden="true"
          :class="{ spin: isRefreshingDevices }"
          viewBox="0 0 24 24"
          width="16"
          height="16"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <path d="M21.5 2v6h-6M21.34 15.57a10 10 0 1 1-.57-8.38l5.67-5.67" />
        </svg>
        <span>Refresh</span>
      </button>
    </div>
  </header>
</template>

<style scoped>
.topbar {
  flex-shrink: 0;
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 10px 24px;
  background: #161922;
  border-bottom: 1px solid #232838;
}

.brand {
  display: flex;
  align-items: center;
  gap: 12px;
}

.brand-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 40px;
  height: 40px;
  border-radius: 10px;
  background: linear-gradient(135deg, #3b82f6, #6366f1);
  color: white;
  box-shadow: 0 4px 12px rgba(59, 130, 246, 0.3);
}

.brand-title-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.brand-title {
  margin: 0;
  font-size: 1.15rem;
  font-weight: 700;
  letter-spacing: -0.02em;
  color: #f8fafc;
}

.version-badge {
  display: inline-flex;
  align-items: center;
  padding: 2px 8px;
  border-radius: 9999px;
  background: #1e2230;
  border: 1px solid #2d3448;
  color: #94a3b8;
  font-size: 0.7rem;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  line-height: 1.3;
  letter-spacing: 0.01em;
}

.brand-sub {
  margin: 0;
  font-size: 0.75rem;
  color: #94a3b8;
}

.device-panel {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.device-badge {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 36px;
  padding: 6px 14px;
  border-radius: 20px;
  background: #1e2230;
  border: 1px solid #2d3448;
  font-size: 0.85rem;
}

.device-selector-group {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 36px;
  padding: 4px 8px 4px 12px;
  border-radius: 20px;
  background: #1e2230;
  border: 1px solid #2d3448;
  font-size: 0.85rem;
  min-width: 0;
}

.status-indicator {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
  background-color: #64748b;
}

.device-badge.connected .status-indicator,
.device-selector-group.connected .status-indicator {
  background-color: #10b981;
  box-shadow: 0 0 8px #10b981;
}

.device-selector-group.warning .status-indicator {
  background-color: #f59e0b;
  box-shadow: 0 0 8px rgba(245, 158, 11, 0.7);
}

.device-badge.searching .status-indicator,
.device-selector-group.searching .status-indicator {
  background-color: #f59e0b;
  animation: pulse-dot 1.2s infinite ease-in-out;
}

.device-select-label {
  font-size: 0.72rem;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: #94a3b8;
  flex-shrink: 0;
  cursor: pointer;
}

.device-select {
  color-scheme: dark;
  background-color: #161922;
  color: #f1f5f9;
  border: 1px solid #2d3448;
  border-radius: 12px;
  padding: 4px 10px;
  font-family: inherit;
  font-size: 0.84rem;
  font-weight: 500;
  width: clamp(180px, 22vw, 260px);
  min-height: 28px;
  cursor: pointer;
  text-overflow: ellipsis;
  overflow: hidden;
  white-space: nowrap;
  transition:
    border-color 0.15s ease,
    background-color 0.15s ease;
}

.device-select:hover:not(:disabled) {
  background-color: #232838;
  border-color: #3b82f6;
}

.device-select:focus-visible {
  outline: 2px solid #38bdf8;
  outline-offset: 2px;
}

.device-select:disabled {
  opacity: 0.65;
  cursor: not-allowed;
}

.device-select optgroup {
  background-color: #161922;
  color: #94a3b8;
  font-weight: 600;
}

.device-select option {
  background-color: #191c26;
  color: #f1f5f9;
  padding: 6px 10px;
}

@supports (appearance: base-select) {
  .device-select,
  .device-select::picker(select) {
    appearance: base-select;
  }

  .device-select {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .device-select::picker-icon {
    color: #94a3b8;
    transition: transform 0.15s ease;
  }

  .device-select:open::picker-icon {
    transform: rotate(180deg);
  }

  .device-select::picker(select) {
    background-color: #191c26;
    color: #f1f5f9;
    border: 1px solid #333a4f;
    border-radius: 10px;
    padding: 6px;
    margin-top: 6px;
    min-width: max(260px, anchor-size(width));
    max-width: 420px;
    box-shadow:
      0 12px 28px rgba(0, 0, 0, 0.55),
      0 2px 8px rgba(0, 0, 0, 0.35);
  }

  .device-select optgroup {
    background: transparent;
    color: #94a3b8;
    font-size: 0.72rem;
    font-weight: 700;
    padding: 6px 8px 2px 8px;
  }

  .device-select option {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 10px;
    border-radius: 6px;
    font-size: 0.82rem;
    color: #e2e8f0;
    cursor: pointer;
  }

  .device-select option:hover {
    background-color: #232838;
  }

  .device-select option:checked {
    background-color: #1d4ed8;
    color: #ffffff;
    font-weight: 600;
  }

  .device-select option::checkmark {
    color: #93c5fd;
  }
}

.device-name {
  font-weight: 500;
  color: #f1f5f9;
}

.device-name.not-connected {
  color: #94a3b8;
}
</style>
