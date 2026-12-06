<script setup lang="ts">
defineProps<{
  backupPath: string
  keepDriveAwake: boolean
  hasSelectedDevice: boolean
  isScanning: boolean
  isCancellingScan: boolean
  isSyncing: boolean
  isCancellingSync: boolean
  pendingCount: number
  scanButtonLabel: string
}>()

const emit = defineEmits<{
  (e: 'update:backupPath', value: string): void
  (e: 'update:keepDriveAwake', value: boolean): void
  (e: 'browse'): void
  (e: 'scan'): void
  (e: 'cancel-scan'): void
  (e: 'start-sync'): void
  (e: 'skip-current'): void
  (e: 'cancel-sync'): void
}>()

function onPathInput(event: Event) {
  const input = event.target as HTMLInputElement | null
  emit('update:backupPath', input?.value ?? '')
}

function onKeepAwakeChange(event: Event) {
  const input = event.target as HTMLInputElement | null
  emit('update:keepDriveAwake', Boolean(input?.checked))
}
</script>

<template>
  <section class="control-card">
    <div class="folder-row">
      <div class="input-group">
        <label class="input-label">
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            stroke="currentColor"
            stroke-width="2"
            fill="none">
            <path
              d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"></path>
          </svg>
          <span>Backup Directory:</span>
        </label>
        <div class="input-with-button">
          <input
            :value="backupPath"
            type="text"
            class="text-input"
            placeholder="C:\iPhoneBackup (Click Browse to select...)"
            :disabled="isSyncing || isScanning"
            @input="onPathInput" />
          <button
            class="btn btn-secondary"
            :disabled="isSyncing || isScanning"
            @click="emit('browse')">
            Browse...
          </button>
        </div>
      </div>

      <div class="actions-group">
        <button
          type="button"
          class="btn btn-primary"
          :disabled="!hasSelectedDevice || isScanning || isSyncing"
          @click="emit('scan')">
          <svg
            v-if="!isScanning"
            aria-hidden="true"
            viewBox="0 0 24 24"
            width="16"
            height="16"
            stroke="currentColor"
            stroke-width="2"
            fill="none">
            <circle cx="11" cy="11" r="8"></circle>
            <line x1="21" y1="21" x2="16.65" y2="16.65"></line>
          </svg>
          <span v-else class="spinner-small"></span>
          <span>{{ scanButtonLabel }}</span>
        </button>

        <button
          v-if="isScanning"
          class="btn btn-danger"
          :disabled="isCancellingScan"
          title="Cancel the ongoing scan"
          @click="emit('cancel-scan')">
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            stroke="currentColor"
            stroke-width="2"
            fill="none">
            <circle cx="12" cy="12" r="10"></circle>
            <line x1="15" y1="9" x2="9" y2="15"></line>
            <line x1="9" y1="9" x2="15" y2="15"></line>
          </svg>
          <span>{{ isCancellingScan ? 'Cancelling...' : 'Cancel Scan' }}</span>
        </button>

        <button
          class="btn btn-success"
          :disabled="isSyncing || isScanning || pendingCount === 0"
          @click="emit('start-sync')">
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            stroke="currentColor"
            stroke-width="2"
            fill="none">
            <polyline points="23 4 23 10 17 10"></polyline>
            <polyline points="1 20 1 14 7 14"></polyline>
            <path
              d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"></path>
          </svg>
          <span>{{ isSyncing ? 'Syncing...' : 'Start Sync' }}</span>
        </button>

        <button
          v-if="isSyncing"
          class="btn btn-warning"
          title="Skip this file and add to skip list (Shortcut: S)"
          @click="emit('skip-current')">
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            stroke="currentColor"
            stroke-width="2"
            fill="none">
            <polygon points="5 4 15 12 5 20 5 4"></polygon>
            <line x1="19" y1="5" x2="19" y2="19"></line>
          </svg>
          <span>Skip Current</span>
          <kbd class="kbd-badge">S</kbd>
        </button>

        <button
          v-if="isSyncing"
          class="btn btn-danger"
          :disabled="isCancellingSync"
          title="Stop synchronization immediately"
          @click="emit('cancel-sync')">
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            stroke="currentColor"
            stroke-width="2"
            fill="none">
            <rect
              x="6"
              y="6"
              width="12"
              height="12"
              rx="2"
              fill="currentColor"></rect>
          </svg>
          <span>{{ isCancellingSync ? 'Stopping...' : 'Stop Sync' }}</span>
        </button>
      </div>
    </div>

    <div class="options-row">
      <label
        class="keep-awake-toggle"
        :class="{ disabled: isSyncing || isScanning }"
        title="Periodically flushes a tiny hidden keep-alive file in the backup directory and holds a Windows wake lock so external HDDs do not spin down or freeze during long operations">
        <input
          type="checkbox"
          :checked="keepDriveAwake"
          :disabled="isSyncing || isScanning"
          @change="onKeepAwakeChange" />
        <span>Keep backup drive &amp; PC awake during scan/sync</span>
        <span class="keep-awake-hint">(prevents external HDD sleep)</span>
      </label>
    </div>
  </section>
</template>

<style scoped>
.control-card {
  flex-shrink: 0;
  background: #161922;
  border: 1px solid #232838;
  border-radius: 12px;
  padding: 12px 18px;
}

.folder-row {
  display: flex;
  justify-content: space-between;
  align-items: flex-end;
  gap: 20px;
  flex-wrap: wrap;
}

.input-group {
  flex: 1;
  min-width: 320px;
}

.input-label {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 0.8rem;
  font-weight: 600;
  color: #94a3b8;
  margin-bottom: 6px;
}

.input-with-button {
  display: flex;
  gap: 8px;
}

.text-input {
  flex: 1;
  background: #0f1117;
  border: 1px solid #2d3448;
  border-radius: 8px;
  padding: 8px 12px;
  color: #f8fafc;
  font-size: 0.875rem;
  font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
  outline: none;
  transition: border-color 0.2s;
}

.text-input:focus {
  border-color: #3b82f6;
}

.actions-group {
  display: flex;
  gap: 8px;
  align-items: center;
}

.options-row {
  margin-top: 10px;
  padding-top: 8px;
  border-top: 1px solid #232838;
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.keep-awake-toggle {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-size: 0.78rem;
  color: #cbd5e1;
  cursor: pointer;
  user-select: none;
}

.keep-awake-toggle.disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

.keep-awake-toggle input[type='checkbox'] {
  accent-color: #3b82f6;
  width: 14px;
  height: 14px;
  cursor: inherit;
}

.keep-awake-hint {
  color: #64748b;
  font-size: 0.74rem;
}
</style>
