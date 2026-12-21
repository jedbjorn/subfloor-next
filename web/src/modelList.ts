// Display helpers for the harness model lists. See src/models/catalog.rs.
export interface Named { id: string; label?: string }

/** A listed model by its harness label, with the ID it saves. */
export function optionText(m: Named) {
  return m.label && m.label !== m.id ? m.label + ' · ' + m.id : m.id
}

/** The age of a list, measured by the host's clock. */
export function updatedAgo(seconds: number | null) {
  if (seconds === null) return ''
  if (seconds < 60) return 'updated just now'
  if (seconds < 3600) return 'updated ' + Math.floor(seconds / 60) + ' min ago'
  if (seconds < 86400) return 'updated ' + Math.floor(seconds / 3600) + ' h ago'
  return 'updated ' + Math.floor(seconds / 86400) + ' d ago'
}

/** Reported levels win. Otherwise the saved Codex catalog, then the provider's full set. */
export function effortChoices(reported: string[] | undefined, cached: string[] | undefined, all: string[]) {
  if (reported?.length) return reported
  return cached?.length ? cached : all
}
