import type { Run } from './api'

// Keep the host, project name and operator identity out of the model's prompt.
const marker = 'Private source · '
export const quoteHeading = 'Unverified context from '
const uuid = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}'
export const turnId = new RegExp('^' + uuid + '$')
const reference = new RegExp('^' + marker + '(/\\?conversation=(' + uuid + ')&turn=(' + uuid + '))$', 'm')

export function sourceLine(run: Run) {
  return marker + '/?conversation=' + run.conversation_id + '&turn=' + run.id
}

// Only this exact local link is interactive. The rest of a prompt stays plain text.
export function sourceReference(prompt: string) {
  const found = reference.exec(prompt)
  if (!found) return
  const [line, href, conversation, turn] = found
  const before = prompt.slice(0, found.index)
  // Every line in a quote has a prefix, even if it looks like this heading.
  const start = before.lastIndexOf('\n\n' + quoteHeading)
  const question = (start < 0 ? before : before.slice(0, start)).trimEnd()
  return { href, conversation, turn, question, before, after: prompt.slice(found.index + line.length) }
}

export function excerpt(label: string, value: string, limit: number) {
  const points = Array.from(value.replace(/\r\n?/g, '\n'))
  const text = points.slice(0, limit).join('')
  const shortened = points.length > limit ? `First ${limit} of ${points.length} characters` : ''
  // The host looks for manual $skill mentions anywhere in a submitted prompt.
  // Space them out only in quoted text, never in the new assignment.
  const inert = text.replace(/\$(?=[a-z])/g, '$ ')
  const heading = shortened ? label + ' · ' + shortened : label
  return { text: heading + '\n' + inert.replace(/^/gm, '> '), shortened, spaced: text !== inert }
}
