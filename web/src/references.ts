export interface ItemRef {
  id: string
  number: number
  title: string
}

/** A Build or sprint, by the name it had at launch: "Quick fix #12". */
export interface WorkRef extends ItemRef {
  label?: 'Quick fix' | 'Mini-sprint' | 'Sprint'
  unit?: number
}

// Old snapshots may have lost a name or number. Never substitute a
// different revision, the current title, a list position or a UUID.
type Label = { number?: number | null; title?: string | null }

export function reference({ number, title }: Label, kind = '') {
  // Keep the label on one logical line and prevent embedded directional
  // overrides from reordering the number or the following revision.
  const name = typeof title === 'string'
    ? title.replace(/\p{Bidi_Control}/gu, '').replace(/[\p{Cc}\s]+/gu, ' ').trim()
    : ''
  const prefix = number && Number.isSafeInteger(number) && number > 0 ? '#' + number : 'Number unavailable'
  return (kind ? kind + ' ' : '') + prefix + ' · ' + (name || 'Name unavailable')
}

export function streamLabel(stream: { number?: number | null; name: string }) {
  return reference({ number: stream.number, title: stream.name }, 'Stream')
}

export function specLabel(spec: Label & { revision: number }) {
  return reference(spec, 'Spec') + ' · revision ' + spec.revision
}

export function documentLabel(doc: Label & { kind: 'doc' | 'spec'; revision: number }) {
  return doc.kind === 'spec' ? specLabel(doc) : reference(doc, 'Doc') + ' · revision ' + doc.revision
}

export function featureLabel(feature?: Label | null) {
  return feature ? reference(feature, 'Feature') : 'Feature unavailable'
}

// A bare #N addresses this list's own records. An explicit typed reference
// can also find a linked item, even if its number coincides with another.
export function matchesItem(query: string, item: ItemRef, ...text: (string | undefined)[]) {
  const term = query.trim().toLowerCase()
  if (!term) return true
  if (/^#\d+$/.test(term)) return item.number === Number(term.slice(1))
  return text.some(part => part?.toLowerCase().includes(term))
}
