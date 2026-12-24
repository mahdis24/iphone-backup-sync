<script setup lang="ts">
import type {
  CheckpointBannerState,
  DeviceInfo,
  PartialScanWarningState
} from '../types'

defineProps<{
  selectedDevice: DeviceInfo | null
  checkpointBanner: CheckpointBannerState | null
  partialScanWarning: PartialScanWarningState | null
  isBusy?: boolean
  isConfirmingBaseline?: boolean
  syncError: string | null
  syncWarning: string | null
  syncNotice: string | null
}>()

const emit = defineEmits<{
  (e: 'resume-scan'): void
  (e: 'discard-checkpoint'): void
  (e: 'confirm-full-scan'): void
}>()
</script>

<template>
  <div
    v-if="selectedDevice && selectedDevice.is_mass_storage"
    role="status"
    class="alert alert-warning">
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width="18"
      height="18"
      stroke="currentColor"
      stroke-width="2"
      fill="none">
      <path
        d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"></path>
      <line x1="12" y1="9" x2="12" y2="13"></line>
      <line x1="12" y1="17" x2="12.01" y2="17"></line>
    </svg>
    <span>
      <strong>{{ selectedDevice.name }}</strong> is detected as a storage drive,
      not an iPhone. Choose your iPhone in the Source selector above unless you
      intentionally want to scan this drive.
    </span>
  </div>

  <div
    v-if="checkpointBanner"
    role="status"
    class="alert alert-checkpoint"
    :class="
      checkpointBanner.variant === 'warning' ? 'alert-warning' : 'alert-info'
    ">
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width="18"
      height="18"
      stroke="currentColor"
      stroke-width="2"
      fill="none">
      <polyline points="23 4 23 10 17 10"></polyline>
      <path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"></path>
    </svg>
    <div class="banner-body">
      <div class="checkpoint-text">
        <span>{{ checkpointBanner.message }}</span>
        <span v-if="checkpointBanner.hint" class="checkpoint-hint">
          {{ checkpointBanner.hint }}
        </span>
      </div>
      <div class="banner-actions">
        <button
          type="button"
          class="btn btn-sm"
          :class="
            checkpointBanner.variant === 'warning' ?
              'btn-warning'
            : 'btn-primary'
          "
          :disabled="!checkpointBanner.canResume"
          @click="emit('resume-scan')">
          {{ checkpointBanner.actionLabel }}
        </button>
        <button
          type="button"
          class="btn btn-secondary btn-sm"
          @click="emit('discard-checkpoint')">
          Discard
        </button>
      </div>
    </div>
  </div>

  <div v-if="syncError" role="alert" class="alert alert-error">
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width="18"
      height="18"
      stroke="currentColor"
      stroke-width="2"
      fill="none">
      <circle cx="12" cy="12" r="10"></circle>
      <line x1="12" y1="8" x2="12" y2="12"></line>
      <line x1="12" y1="16" x2="12.01" y2="16"></line>
    </svg>
    <span>{{ syncError }}</span>
  </div>

  <div
    v-if="partialScanWarning"
    role="status"
    class="alert alert-warning">
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width="18"
      height="18"
      stroke="currentColor"
      stroke-width="2"
      fill="none">
      <path
        d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"></path>
      <line x1="12" y1="9" x2="12" y2="13"></line>
      <line x1="12" y1="17" x2="12.01" y2="17"></line>
    </svg>
    <div class="banner-body">
      <span class="alert-multiline banner-text-wrap">{{
        partialScanWarning.message
      }}</span>
      <div
        v-if="partialScanWarning.filesCount > 0"
        class="banner-actions">
        <button
          type="button"
          class="btn btn-warning btn-sm"
          :disabled="isBusy || isConfirmingBaseline"
          @click="emit('confirm-full-scan')">
          {{ isConfirmingBaseline ? 'Saving...' : 'Confirm Full Scan' }}
        </button>
      </div>
    </div>
  </div>

  <div v-if="syncWarning" role="status" class="alert alert-warning">
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width="18"
      height="18"
      stroke="currentColor"
      stroke-width="2"
      fill="none">
      <path
        d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"></path>
      <line x1="12" y1="9" x2="12" y2="13"></line>
      <line x1="12" y1="17" x2="12.01" y2="17"></line>
    </svg>
    <span class="alert-multiline">{{ syncWarning }}</span>
  </div>

  <div
    v-if="syncNotice"
    role="status"
    aria-live="polite"
    class="alert alert-info">
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width="18"
      height="18"
      stroke="currentColor"
      stroke-width="2"
      fill="none">
      <circle cx="12" cy="12" r="10"></circle>
      <line x1="12" y1="16" x2="12" y2="12"></line>
      <line x1="12" y1="8" x2="12.01" y2="8"></line>
    </svg>
    <span>{{ syncNotice }}</span>
  </div>
</template>

<style scoped>
.alert {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 14px;
  border-radius: 8px;
  font-size: 0.85rem;
}

.alert-error {
  background: rgba(220, 38, 38, 0.15);
  border: 1px solid rgba(220, 38, 38, 0.3);
  color: #fca5a5;
}

.alert-info {
  background: rgba(59, 130, 246, 0.15);
  border: 1px solid rgba(59, 130, 246, 0.3);
  color: #93c5fd;
}

.alert-warning {
  background: rgba(245, 158, 11, 0.14);
  border: 1px solid rgba(245, 158, 11, 0.35);
  color: #fcd34d;
}

.alert svg {
  flex-shrink: 0;
}

.alert-multiline {
  white-space: pre-line;
}

.banner-body {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.banner-text-wrap {
  flex: 1 1 320px;
  min-width: 0;
}

.checkpoint-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.checkpoint-hint {
  font-size: 0.78rem;
  opacity: 0.85;
}

.banner-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}
</style>
