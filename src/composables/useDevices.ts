import { computed, ref, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import type { DeviceInfo } from '../types'
import { getErrorMessage } from '../utils/format'

export interface UseDevicesOptions {
  isBusy: Ref<boolean>
  onDeviceChanged: (
    nextDevice: DeviceInfo | null,
    prevId: string | null,
    manual: boolean
  ) => void
  onError: (message: string) => void
}

/**
 * Manages connected WPD / storage device discovery, categorization, and selection.
 */
export function useDevices(options: UseDevicesOptions) {
  const devices = ref<DeviceInfo[]>([])
  const selectedDevice = ref<DeviceInfo | null>(null)
  const hasManualDeviceSelection = ref(false)
  const isRefreshingDevices = ref(false)

  const appleDevices = computed(() =>
    devices.value.filter(
      (d) => d.category === 'iphone' || d.category === 'apple_device'
    )
  )
  const otherPortableDevices = computed(() =>
    devices.value.filter((d) => d.category === 'portable_device')
  )
  const massStorageDevices = computed(() =>
    devices.value.filter((d) => d.category === 'mass_storage')
  )

  const isSelectedAppleDevice = computed(
    () =>
      selectedDevice.value !== null &&
      (selectedDevice.value.is_iphone ||
        selectedDevice.value.category === 'apple_device')
  )

  const noIphonePlaceholderLabel = computed(() => {
    const count = devices.value.length
    return `No iPhone detected (${count} other ${count === 1 ? 'device' : 'devices'})`
  })

  function setSelectedDevice(nextDevice: DeviceInfo | null, manual: boolean) {
    const prevId = selectedDevice.value?.id ?? null
    const nextId = nextDevice?.id ?? null

    selectedDevice.value = nextDevice
    hasManualDeviceSelection.value = manual && nextDevice !== null

    if (prevId !== nextId) {
      options.onDeviceChanged(nextDevice, prevId, manual)
    }
  }

  function selectDeviceById(nextId: string) {
    if (isRefreshingDevices.value || options.isBusy.value) return
    const nextDev = devices.value.find((d) => d.id === nextId) ?? null
    setSelectedDevice(nextDev, nextDev !== null)
  }

  async function refreshDevices() {
    if (isRefreshingDevices.value || options.isBusy.value) return
    isRefreshingDevices.value = true
    try {
      const list = await invoke<DeviceInfo[]>('get_devices')
      devices.value = list

      const prevId = selectedDevice.value?.id ?? null
      const stillConnected =
        prevId ? (list.find((d) => d.id === prevId) ?? null) : null
      const preferredApple =
        list.find((d) => d.is_iphone) ??
        list.find((d) => d.category === 'apple_device') ??
        null

      if (hasManualDeviceSelection.value && stillConnected) {
        setSelectedDevice(stillConnected, true)
      } else if (preferredApple) {
        setSelectedDevice(preferredApple, false)
      } else if (stillConnected && !stillConnected.is_mass_storage) {
        setSelectedDevice(stillConnected, false)
      } else {
        // Never auto-select external HDDs / mass storage drives when no iPhone is found.
        setSelectedDevice(null, false)
      }
    } catch (err: unknown) {
      console.error('Failed to get devices:', err)
      options.onError(
        getErrorMessage(err, 'Failed to enumerate connected devices')
      )
    } finally {
      isRefreshingDevices.value = false
    }
  }

  return {
    devices,
    selectedDevice,
    isRefreshingDevices,
    appleDevices,
    otherPortableDevices,
    massStorageDevices,
    isSelectedAppleDevice,
    noIphonePlaceholderLabel,
    selectDeviceById,
    refreshDevices
  }
}
