<script setup lang="ts">
import { computed } from 'vue'
import type { ScanProgressPayload } from '../types'

const props = defineProps<{
  scanProgress: ScanProgressPayload | null
  isCancellingScan: boolean
  isSelectedAppleDevice: boolean
}>()

const emit = defineEmits<{
  (e: 'cancel-scan'): void
}>()

const scanPhaseTitle = computed(() => {
  const targetLabel = props.isSelectedAppleDevice ? 'iPhone' : 'Device'
  if (!props.scanProgress) return `Connecting to ${targetLabel}`
  switch (props.scanProgress.stage) {
    case 'connecting':
      return `Opening ${targetLabel} Session`
    case 'enumerating':
      return `Scanning ${targetLabel} Media Storage`
    case 'indexing':
      return 'Indexing Local Backup Directory'
    case 'classifying':
      return `Comparing ${targetLabel} Files with Backup`
    case 'completed':
      return 'Scan Complete'
    case 'incomplete':
      return 'Scan Incomplete'
    default:
      return `Scanning ${targetLabel}`
  }
})

const scanBadgeText = computed(() => {
  if (!props.scanProgress) return ''
  if (props.scanProgress.stage === 'enumerating') {
    return `${props.scanProgress.current.toLocaleString()} files found`
  }
  if (props.scanProgress.stage === 'indexing') {
    return `${props.scanProgress.current.toLocaleString()} files indexed`
  }
  if (
    props.scanProgress.stage === 'classifying' &&
    props.scanProgress.total > 0
  ) {
    return `${props.scanProgress.current.toLocaleString()} / ${props.scanProgress.total.toLocaleString()} (${props.scanProgress.percent}%)`
  }
  if (props.scanProgress.current > 0) {
    return `${props.scanProgress.current.toLocaleString()} items`
  }
  return ''
})
</script>

<template>
  <section class="scan-progress-card">
    <div class="scan-progress-header">
      <div class="scan-progress-title-block">
        <span class="scan-pulse-ring"></span>
        <div>
          <div class="scan-phase-title">{{ scanPhaseTitle }}</div>
          <div class="scan-phase-sub">
            <span class="scan-live-message">{{
              scanProgress?.message || 'Communicating with iPhone...'
            }}</span>
          </div>
        </div>
      </div>
      <div class="scan-header-actions">
        <div v-if="scanBadgeText" class="scan-badge">
          {{ scanBadgeText }}
        </div>
        <button
          class="btn btn-secondary btn-xs"
          :disabled="isCancellingScan"
          title="Cancel Scan"
          @click="emit('cancel-scan')">
          {{ isCancellingScan ? 'Cancelling...' : 'Cancel' }}
        </button>
      </div>
    </div>
    <div class="scan-track">
      <div
        class="scan-fill-real"
        :style="{ width: `${scanProgress?.percent || 5}%` }"></div>
    </div>
    <div class="scan-stats-footer">
      <span class="scan-footer-left">
        <span v-if="scanProgress?.stage === 'connecting'"
          >Opening MTP session... Keep iPhone unlocked.</span
        >
        <span v-else-if="scanProgress?.stage === 'enumerating'"
          >Enumerating camera roll and media folders...</span
        >
        <span v-else-if="scanProgress?.stage === 'indexing'"
          >Indexing files in local backup folder...</span
        >
        <span v-else-if="scanProgress?.stage === 'classifying'"
          >Comparing iPhone files against backup...</span
        >
        <span v-else>Scanning storage...</span>
      </span>
      <span class="scan-footer-right font-mono"
        >{{ scanProgress?.percent || 5 }}%</span
      >
    </div>
  </section>
</template>

<style scoped>
.scan-progress-card {
  flex-shrink: 0;
  background: #161922;
  border: 1px solid #3b82f6;
  box-shadow: 0 0 15px rgba(59, 130, 246, 0.15);
  border-radius: 12px;
  padding: 12px 18px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.scan-progress-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.scan-progress-title-block {
  display: flex;
  align-items: center;
  gap: 12px;
}

.scan-pulse-ring {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: #3b82f6;
  box-shadow: 0 0 0 rgba(59, 130, 246, 0.7);
  animation: pulse-ring 1.4s infinite cubic-bezier(0.66, 0, 0, 1);
}

@keyframes pulse-ring {
  0% {
    box-shadow: 0 0 0 0 rgba(59, 130, 246, 0.7);
  }
  70% {
    box-shadow: 0 0 0 8px rgba(59, 130, 246, 0);
  }
  100% {
    box-shadow: 0 0 0 0 rgba(59, 130, 246, 0);
  }
}

.scan-phase-title {
  font-weight: 600;
  font-size: 0.95rem;
  color: #f8fafc;
}

.scan-phase-sub {
  font-size: 0.75rem;
  color: #94a3b8;
  margin-top: 2px;
}

.scan-live-message {
  color: #94a3b8;
}

.scan-header-actions {
  display: flex;
  align-items: center;
  gap: 10px;
}

.scan-badge {
  font-size: 0.75rem;
  padding: 4px 10px;
  border-radius: 12px;
  background: rgba(59, 130, 246, 0.15);
  border: 1px solid rgba(59, 130, 246, 0.3);
  color: #60a5fa;
  font-weight: 600;
}

.scan-track {
  height: 8px;
  background: #0f1117;
  border-radius: 4px;
  overflow: hidden;
  position: relative;
}

.scan-fill-real {
  height: 100%;
  background: linear-gradient(90deg, #3b82f6, #60a5fa);
  border-radius: 4px;
  transition: width 0.25s ease-out;
}

.scan-stats-footer {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-size: 0.72rem;
  color: #94a3b8;
  margin-top: 2px;
}

.scan-footer-left {
  color: #64748b;
}

.scan-footer-right {
  color: #38bdf8;
  font-weight: 600;
}
</style>
