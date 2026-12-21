import type { Output } from './api'
import { now } from './clock.svelte'

export const types = { image: 'Image', video: 'Video', deck: 'Deck', markdown: 'Markdown' }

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
  return file.expired || (!file.kept_at && Date.parse(file.expires_at) <= now())
}
