<script setup lang="ts">
import type { ScanSummary, TabType } from '../types'

defineProps<{
  summary: ScanSummary
  activeTab: TabType
}>()

const emit = defineEmits<{
  (e: 'select-tab', tab: TabType): void
}>()
</script>

<template>
  <section class="metrics-grid">
    <div
      class="metric-card clickable"
      :class="{ active: activeTab === 'all' }"
      title="Filter: All iPhone Files"
      @click="emit('select-tab', 'all')">
      <div class="metric-icon blue">
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <rect x="5" y="2" width="14" height="20" rx="2" ry="2"></rect>
          <line x1="12" y1="18" x2="12" y2="18.01"></line>
        </svg>
      </div>
      <div class="metric-content">
        <div class="metric-val">{{ summary.total_iphone_files }}</div>
        <div class="metric-lbl">Total on iPhone</div>
      </div>
    </div>

    <div
      class="metric-card clickable"
      :class="{ active: activeTab === 'all' }"
      title="Filter: Total in Backup"
      @click="emit('select-tab', 'all')">
      <div class="metric-icon purple">
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <ellipse cx="12" cy="5" rx="9" ry="3"></ellipse>
          <path d="M21 12c0 1.66-4 3-9 3s-9-1.34-9-3"></path>
          <path d="M3 5v14c0 1.66 4 3 9 3s9-1.34 9-3V5"></path>
        </svg>
      </div>
      <div class="metric-content">
        <div class="metric-val">{{ summary.total_backup_files }}</div>
        <div class="metric-lbl">Total in Backup</div>
      </div>
    </div>

    <div
      class="metric-card new-card clickable"
      :class="{
        highlight: summary.new_count > 0,
        active: activeTab === 'new'
      }"
      title="Filter: NEW Files"
      @click="emit('select-tab', 'new')">
      <div class="metric-icon green">
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <path d="M12 5v14M5 12h14"></path>
        </svg>
      </div>
      <div class="metric-content">
        <div class="metric-val text-green">{{ summary.new_count }}</div>
        <div class="metric-lbl">NEW Files</div>
      </div>
    </div>

    <div
      class="metric-card mismatch-card clickable"
      :class="{
        highlight: summary.mismatch_count > 0,
        active: activeTab === 'mismatch'
      }"
      title="Filter: Size Mismatch Files"
      @click="emit('select-tab', 'mismatch')">
      <div class="metric-icon amber">
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <path
            d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"></path>
          <line x1="12" y1="9" x2="12" y2="13"></line>
          <line x1="12" y1="17" x2="12.01" y2="17"></line>
        </svg>
      </div>
      <div class="metric-content">
        <div class="metric-val text-amber">{{ summary.mismatch_count }}</div>
        <div class="metric-lbl">Size Mismatch (_new)</div>
      </div>
    </div>

    <div
      class="metric-card clickable"
      :class="{ active: activeTab === 'all' }"
      title="Filter: Verified Backed-up Files"
      @click="emit('select-tab', 'all')">
      <div class="metric-icon cyan">
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <polyline points="20 6 9 17 4 12"></polyline>
        </svg>
      </div>
      <div class="metric-content">
        <div class="metric-val text-cyan">
          {{ summary.verified_ignored_count }}
        </div>
        <div class="metric-lbl">Already Backed Up</div>
      </div>
    </div>

    <div
      class="metric-card rose clickable"
      :class="{ active: activeTab === 'skiplist' }"
      title="Filter: Blacklisted Files"
      @click="emit('select-tab', 'skiplist')">
      <div class="metric-icon rose">
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <circle cx="12" cy="12" r="10"></circle>
          <line x1="4.93" y1="4.93" x2="19.07" y2="19.07"></line>
        </svg>
      </div>
      <div class="metric-content">
        <div class="metric-val text-rose">{{ summary.skipped_count }}</div>
        <div class="metric-lbl">Blacklisted (Skip List)</div>
      </div>
    </div>
  </section>
</template>

<style scoped>
.metrics-grid {
  flex-shrink: 0;
  display: grid;
  grid-template-columns: repeat(6, minmax(0, 1fr));
  gap: 10px;
}

.metric-card {
  background: #161922;
  border: 1px solid #232838;
  border-radius: 10px;
  padding: 10px 14px;
  display: flex;
  align-items: center;
  gap: 12px;
  transition: all 0.2s;
}

.metric-card.highlight {
  border-color: #3b82f6;
  background: #191e2b;
}

.metric-card.clickable {
  cursor: pointer;
  user-select: none;
}

.metric-card.clickable:hover {
  background: #1e2433;
  border-color: #3b82f6;
  transform: translateY(-1px);
}

.metric-card.clickable.active {
  border-color: #38bdf8;
  box-shadow: 0 0 10px rgba(56, 189, 248, 0.2);
}

.metric-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border-radius: 8px;
}

.metric-icon.blue {
  background: rgba(59, 130, 246, 0.15);
  color: #60a5fa;
}
.metric-icon.purple {
  background: rgba(168, 85, 247, 0.15);
  color: #c084fc;
}
.metric-icon.green {
  background: rgba(16, 185, 129, 0.15);
  color: #34d399;
}
.metric-icon.amber {
  background: rgba(245, 158, 11, 0.15);
  color: #fbbf24;
}
.metric-icon.cyan {
  background: rgba(6, 182, 212, 0.15);
  color: #22d3ee;
}
.metric-icon.rose {
  background: rgba(244, 63, 94, 0.15);
  color: #fb7185;
}

.metric-content {
  display: flex;
  flex-direction: column;
}

.metric-val {
  font-size: 1.25rem;
  font-weight: 700;
  line-height: 1.2;
}

.metric-lbl {
  font-size: 0.7rem;
  color: #94a3b8;
  white-space: nowrap;
}
</style>
