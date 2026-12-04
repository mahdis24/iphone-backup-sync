<script setup lang="ts">
import type { ScannedFile } from '../types'

defineProps<{
  visible: boolean
  x: number
  y: number
  file: ScannedFile | null
  isBusy: boolean
  isSkipped: boolean
}>()

const emit = defineEmits<{
  (e: 'sync-file', file: ScannedFile): void
  (e: 'toggle-skip', file: ScannedFile): void
}>()
</script>

<template>
  <Teleport to="body">
    <div
      v-if="visible && file"
      class="custom-context-menu"
      :style="{ top: `${y}px`, left: `${x}px` }"
      @click.stop>
      <div class="context-menu-header">
        <span class="context-menu-filename" :title="file.filename">
          {{ file.filename }}
        </span>
      </div>
      <div class="context-menu-divider"></div>
      <button
        class="context-menu-item"
        :disabled="isBusy"
        @click="emit('sync-file', file)">
        <svg
          viewBox="0 0 24 24"
          width="14"
          height="14"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <polyline points="23 4 23 10 17 10"></polyline>
          <polyline points="1 20 1 14 7 14"></polyline>
          <path
            d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"></path>
        </svg>
        <span>Sync this file</span>
      </button>
      <button
        class="context-menu-item"
        :disabled="isBusy"
        @click="emit('toggle-skip', file)">
        <svg
          viewBox="0 0 24 24"
          width="14"
          height="14"
          stroke="currentColor"
          stroke-width="2"
          fill="none">
          <circle cx="12" cy="12" r="10"></circle>
          <line x1="4.93" y1="4.93" x2="19.07" y2="19.07"></line>
        </svg>
        <span>{{ isSkipped ? 'Remove from skip list' : 'Skip file' }}</span>
      </button>
    </div>
  </Teleport>
</template>

<style scoped>
.custom-context-menu {
  position: fixed;
  z-index: 9999;
  min-width: 180px;
  background: #191c26;
  border: 1px solid #333a4f;
  border-radius: 8px;
  box-shadow:
    0 8px 24px rgba(0, 0, 0, 0.5),
    0 2px 6px rgba(0, 0, 0, 0.3);
  padding: 6px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  user-select: none;
  animation: context-menu-fade 0.1s ease-out;
}

@keyframes context-menu-fade {
  from {
    opacity: 0;
    transform: scale(0.96);
  }
  to {
    opacity: 1;
    transform: scale(1);
  }
}

.context-menu-header {
  padding: 4px 8px 6px 8px;
}

.context-menu-filename {
  font-size: 0.72rem;
  font-weight: 600;
  color: #94a3b8;
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 170px;
}

.context-menu-divider {
  height: 1px;
  background: #272d3e;
  margin: 2px 0 4px 0;
}

.context-menu-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 7px 10px;
  font-size: 0.8rem;
  font-weight: 500;
  color: #f1f5f9;
  background: transparent;
  border: none;
  border-radius: 6px;
  cursor: pointer;
  text-align: left;
  transition: all 0.12s ease;
}

.context-menu-item:hover:not(:disabled) {
  background: #2563eb;
  color: white;
}

.context-menu-item:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.context-menu-item svg {
  flex-shrink: 0;
}
</style>
