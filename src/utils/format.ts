import type { DeviceInfo } from '../types'

/**
 * Formats a byte count into a human-readable unit string (B, KB, MB, GB, TB).
 */
export function formatBytes(bytes: number, decimals = 1): string {
  if (!bytes || bytes <= 0 || !isFinite(bytes)) return '0 B'
  const k = 1024
  const dm = decimals < 0 ? 0 : decimals
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.max(
    0,
    Math.min(sizes.length - 1, Math.floor(Math.log(bytes) / Math.log(k)))
  )
  return parseFloat((bytes / Math.pow(k, i)).toFixed(dm)) + ' ' + sizes[i]
}

/**
 * Formats a transfer rate in bytes per second into a readable throughput label.
 */
export function formatSpeed(bytesPerSec: number): string {
  if (!bytesPerSec || bytesPerSec <= 0 || !isFinite(bytesPerSec)) {
    return '0 KB/s'
  }
  return `${formatBytes(bytesPerSec, 1)}/s`
}

/**
 * Normalizes a relative path into a case-insensitive key for skip-list and index lookups.
 */
export function normalizeSkipKey(path: string): string {
  return path.replace(/\\/g, '/').replace(/^\/+/, '').toLowerCase()
}

/**
 * Extracts a displayable message from an unknown thrown value or Tauri command rejection.
 */
export function getErrorMessage(
  err: unknown,
  fallback = 'Operation failed'
): string {
  if (typeof err === 'string') return err
  if (err instanceof Error) return err.message
  if (
    err &&
    typeof err === 'object' &&
    'message' in err &&
    typeof (err as { message: unknown }).message === 'string'
  ) {
    return (err as { message: string }).message
  }
  return fallback
}

/**
 * Builds a clear option label for a detected WPD or storage device in the source selector.
 */
export function formatDeviceOptionLabel(dev: DeviceInfo): string {
  const nameLower = dev.name.toLowerCase()
  if (dev.category === 'iphone') {
    if (dev.model && !nameLower.includes(dev.model.toLowerCase())) {
      return `${dev.name} (${dev.model})`
    }
    return nameLower.includes('iphone') ? dev.name : `${dev.name} (iPhone)`
  }
  if (dev.category === 'apple_device') {
    if (dev.model && !nameLower.includes(dev.model.toLowerCase())) {
      return `${dev.name} (${dev.model})`
    }
    return (
        nameLower.includes('apple') ||
          nameLower.includes('ipad') ||
          nameLower.includes('ipod')
      ) ?
        dev.name
      : `${dev.name} (Apple Device)`
  }
  if (dev.category === 'mass_storage') {
    return `${dev.name} (Storage Drive)`
  }
  const protoTag = dev.protocol ? dev.protocol.split(':')[0].trim() : ''
  if (protoTag && !nameLower.includes(protoTag.toLowerCase())) {
    return `${dev.name} (${protoTag})`
  }
  return `${dev.name} (Portable Device)`
}
