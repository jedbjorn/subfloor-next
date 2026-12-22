import type { Limit } from './models.svelte'

// Match models/reserve.rs for each window. A known reserve outlives
// the normal observation period only when the provider gives a reset.
export function currentUsage(limit: Pick<Limit, 'used' | 'reset' | 'checked_at'>, now: number, reserve = 90) {
  const { used, reset, checked_at } = limit
  if (used == null || (reset != null && reset * 1000 <= now)) return null
  if (used >= reserve && reset != null) return used
  return checked_at && Date.parse(checked_at) >= now - 5 * 60000 ? used : null
}
