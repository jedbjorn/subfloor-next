import type { Output } from './api'
import { now } from './clock.svelte'

export const types = { image: 'Image', video: 'Video', deck: 'Deck', markdown: 'Markdown', archive: 'Archive' }

export function fileSize(bytes: number) {
  const units = ['B', 'KiB', 'MiB', 'GiB']
  let value = bytes, index = 0
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024
    index++
  }
  return value.toLocaleString(undefined, { maximumFractionDigits: 1 }) + ' ' + units[index]
}

export function fileDate(date: string) {
  return new Date(date).toLocaleString(undefined, {
    day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit',
  })
}

export function unavailable(file: Output) {
  return file.expired || (!file.kept_at && !!file.expires_at && Date.parse(file.expires_at) <= now())
}

/** What happens to a file, in one short line. */
export function retention(file: Output) {
  if (file.moved_to) return 'Moved to ' + file.moved_to
  if (file.kept_at) return 'Kept'
  if (!file.expires_at) return 'Stays while the work goes on'
  const date = fileDate(file.expires_at)
  if (unavailable(file)) return (file.evidence ? 'Deleted ' : 'Expired ') + date
  return (file.evidence ? 'Deleted on ' : 'Expires ') + date
}
