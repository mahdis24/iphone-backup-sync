<script setup lang="ts">
import { computed } from 'vue'
import type { SyncProgressPayload } from '../types'
import { formatBytes, formatSpeed } from '../utils/format'

const props = defineProps<{
  progress: SyncProgressPayload
  currentFileBarKey: number
}>()

const currentFilePercent = computed(() => {
  if (props.progress.status === 'completed') return 100
  if (props.progress.total_bytes <= 0) return 0
  return Math.min(
    100,
    Math.max(
      0,
      Math.round(
        (props.progress.bytes_copied / props.progress.total_bytes) * 100
      )
    )
  )
})

const overallBatchPercent = computed(() => {
  if (props.progress.total_files <= 0) return 0
  return Math.min(
    100,
    Math.max(
      0,
      Math.round(
        ((props.progress.current_file_index - 1) / props.progress.total_files) *
          100 +
          currentFilePercent.value / props.progress.total_files
      )
    )
  )
})
</script>

<template>
  <section class="progress-card">
    <div class="progress-header">
      <div class="progress-title-block">
        <span class="pulse-indicator" :class="progress.status"></span>
        <span class="file-name-label">
          {{ progress.filename || 'Processing file...' }}
        </span>
        <span class="file-path-sub">
          {{ progress.relative_path }}
        </span>
      </div>

      <div class="progress-stats">
        <span class="speed-pill">
          {{ formatSpeed(progress.speed_bytes_sec) }}
        </span>
        <span class="counter-pill">
          {{ progress.current_file_index }} / {{ progress.total_files }} files
        </span>
      </div>
    </div>

    <div class="progress-bar-wrapper">
      <div class="bar-info">
        <span
          >Current File: {{ formatBytes(progress.bytes_copied) }} /
          {{ formatBytes(progress.total_bytes) }}</span
        >
        <span class="percent-label">{{ currentFilePercent }}%</span>
      </div>
      <div class="progress-track">
        <div
          :key="currentFileBarKey"
          class="progress-fill current-file"
          :style="{ width: `${currentFilePercent}%` }"></div>
      </div>
    </div>

    <div class="progress-bar-wrapper">
      <div class="bar-info">
        <span>Overall Batch Progress</span>
        <span class="percent-label">{{ overallBatchPercent }}%</span>
      </div>
      <div class="progress-track">
        <div
          class="progress-fill batch"
          :style="{ width: `${overallBatchPercent}%` }"></div>
      </div>
    </div>
  </section>
</template>

<style scoped>
.progress-card {
  flex-shrink: 0;
  background: #161922;
  border: 1px solid #3b82f6;
  box-shadow: 0 0 15px rgba(59, 130, 246, 0.15);
  border-radius: 12px;
  padding: 12px 18px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.progress-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.progress-title-block {
  display: flex;
  align-items: center;
  gap: 8px;
  overflow: hidden;
}

.pulse-indicator {
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: #3b82f6;
  animation: pulse-dot 1s infinite alternate;
}

.file-name-label {
  font-weight: 600;
  font-size: 0.95rem;
  color: #f8fafc;
}

.file-path-sub {
  font-size: 0.75rem;
  color: #64748b;
  font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
}

.progress-stats {
  display: flex;
  gap: 8px;
}

.speed-pill,
.counter-pill {
  font-size: 0.75rem;
  padding: 3px 8px;
  border-radius: 12px;
  background: #1e2230;
  border: 1px solid #2d3448;
}

.speed-pill {
  color: #38bdf8;
  font-weight: 600;
}

.progress-bar-wrapper {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.bar-info {
  display: flex;
  justify-content: space-between;
  font-size: 0.75rem;
  color: #94a3b8;
}

.percent-label {
  font-weight: 700;
  color: #f1f5f9;
}

.progress-track {
  height: 8px;
  background: #0f1117;
  border-radius: 4px;
  overflow: hidden;
}

.progress-fill {
  height: 100%;
  border-radius: 4px;
  transition: width 0.15s ease-out;
}

.progress-fill.current-file {
  background: linear-gradient(90deg, #3b82f6, #60a5fa);
}

.progress-fill.batch {
  background: linear-gradient(90deg, #10b981, #34d399);
}
</style>
