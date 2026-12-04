<script setup lang="ts">
import { computed } from 'vue'

const props = defineProps<{
  skipList: string[]
  searchQuery: string
  isBusy: boolean
}>()

const emit = defineEmits<{
  (e: 'remove', path: string): void
  (e: 'clear-all'): void
}>()

const filteredSkipList = computed(() => {
  const q = props.searchQuery.toLowerCase().trim()
  if (!q) return props.skipList
  return props.skipList.filter((path) => path.toLowerCase().includes(q))
})
</script>

<template>
  <div class="skiplist-management">
    <div class="skiplist-header">
      <div>
        <h3>Excluded / Blacklisted Files</h3>
        <p>
          Files in this list are automatically skipped during sync to prevent
          repeated stalls or crashes.
        </p>
      </div>
      <button
        v-if="skipList.length > 0"
        class="btn btn-secondary btn-sm"
        :disabled="isBusy"
        @click="emit('clear-all')">
        Clear Entire Skip List
      </button>
    </div>

    <div v-if="skipList.length === 0" class="empty-state">
      <svg
        viewBox="0 0 24 24"
        width="40"
        height="40"
        stroke="currentColor"
        stroke-width="1.5"
        fill="none">
        <polyline points="20 6 9 17 4 12"></polyline>
      </svg>
      <p>No files are currently blacklisted in the skip list.</p>
    </div>

    <div v-else-if="filteredSkipList.length === 0" class="empty-state">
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
      <p>No skip list entries matched your filter criteria.</p>
    </div>

    <div v-else class="table-container">
      <table class="data-table">
        <thead>
          <tr>
            <th style="width: 60px">#</th>
            <th>Relative Path</th>
            <th style="width: 140px; text-align: right">Action</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(path, idx) in filteredSkipList" :key="path">
            <td class="col-idx">{{ idx + 1 }}</td>
            <td class="col-path font-mono" :title="path">
              <span class="col-text-truncate">{{ path }}</span>
            </td>
            <td style="text-align: right">
              <button
                class="btn btn-secondary btn-xs"
                :disabled="isBusy"
                title="Remove file from skip list"
                @click="emit('remove', path)">
                Remove
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>

<style scoped>
.skiplist-management {
  flex: 1;
  min-height: 0;
  padding: 14px 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
  overflow: hidden;
}

.skiplist-header {
  flex-shrink: 0;
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.skiplist-header h3 {
  margin: 0 0 4px 0;
  color: #f8fafc;
  font-size: 0.95rem;
}

.skiplist-header p {
  margin: 0;
  font-size: 0.75rem;
  color: #94a3b8;
}
</style>
