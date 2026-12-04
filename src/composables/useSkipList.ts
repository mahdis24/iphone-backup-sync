import { computed, ref, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import type { FileClassification, ScannedFile } from '../types'
import { getErrorMessage, normalizeSkipKey } from '../utils/format'

export interface UseSkipListOptions {
  isBusy: Ref<boolean>
  findScannedFile: (relativePath: string) => ScannedFile | undefined
  transitionFileStatus: (
    file: ScannedFile,
    nextStatus: FileClassification,
    errorMsg?: string
  ) => void
  restoreAllSkippedInFiles: (
    computeStatus: (file: ScannedFile) => FileClassification
  ) => void
  onFlushFiles: () => void
  onClearErrorIfNoErrors: () => void
  onNotice: (msg: string) => void
  onError: (msg: string) => void
}

function computeRestoredStatus(file: ScannedFile): FileClassification {
  if (file.existing_size != null) {
    return file.existing_size === file.size ? 'VERIFIED_IGNORED' : 'MISMATCH'
  }
  return 'NEW'
}

/**
 * Manages the persisted blacklist / skip list and keeps scanned file statuses synchronized.
 */
export function useSkipList(options: UseSkipListOptions) {
  const skipList = ref<string[]>([])

  const skipListSet = computed(() => {
    return new Set(skipList.value.map(normalizeSkipKey))
  })

  function isInSkipList(path: string): boolean {
    return skipListSet.value.has(normalizeSkipKey(path))
  }

  function appendSkipEntryLocally(relativePath: string) {
    const normalizedKey = normalizeSkipKey(relativePath)
    if (!skipListSet.value.has(normalizedKey)) {
      skipList.value = [...skipList.value, normalizedKey].sort()
    }
  }

  async function refreshSkipList() {
    try {
      skipList.value = await invoke<string[]>('get_skip_list')
    } catch (err: unknown) {
      console.error('Failed to load skip list:', err)
    }
  }

  async function addToSkipList(path: string) {
    try {
      skipList.value = await invoke<string[]>('add_to_skip_list', {
        relativePath: path
      })
      const file = options.findScannedFile(path)
      if (file) {
        options.transitionFileStatus(file, 'SKIPPED')
        options.onFlushFiles()
        options.onClearErrorIfNoErrors()
      }
      options.onNotice(`File "${path.split('/').pop()}" added to skip list.`)
    } catch (err: unknown) {
      console.error('Failed to add to skip list:', err)
      options.onError(getErrorMessage(err, 'Failed to add file to skip list'))
    }
  }

  async function removeFromSkipList(path: string) {
    try {
      skipList.value = await invoke<string[]>('remove_from_skip_list', {
        relativePath: path
      })
      const file = options.findScannedFile(path)
      if (file && file.status === 'SKIPPED') {
        options.transitionFileStatus(file, computeRestoredStatus(file))
        options.onFlushFiles()
      }
      options.onNotice(
        `File "${path.split('/').pop()}" removed from skip list.`
      )
    } catch (err: unknown) {
      console.error('Failed to remove from skip list:', err)
      options.onError(
        getErrorMessage(err, 'Failed to remove file from skip list')
      )
    }
  }

  async function clearAllSkipList() {
    if (options.isBusy.value) return
    if (!confirm('Are you sure you want to clear the entire skip list?')) return
    try {
      await invoke<string[]>('clear_skip_list')
      skipList.value = []
      options.restoreAllSkippedInFiles(computeRestoredStatus)
      options.onFlushFiles()
      options.onNotice('Skip list cleared.')
    } catch (err: unknown) {
      console.error('Failed to clear skip list:', err)
      options.onError(getErrorMessage(err, 'Failed to clear skip list'))
    }
  }

  return {
    skipList,
    skipListSet,
    isInSkipList,
    appendSkipEntryLocally,
    refreshSkipList,
    addToSkipList,
    removeFromSkipList,
    clearAllSkipList
  }
}
