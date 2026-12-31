import type { MessageWait, RoleMessage } from './api'
import type { StatusState } from './lib/ui'

/** The name the person reads for a role code. */
export const roleName = (role: string) => role === 'OPS' ? 'DevOps' : role

/** DEV 2, ADM · Calculator (the project shows only beside DevOps). */
export function party(role: string, seat?: number, project?: string, withProject = false) {
  return roleName(role) + (seat ? ' ' + seat : '') + (withProject && project ? ' · ' + project : '')
}

export const kindWord: Record<RoleMessage['kind'], string> = {
  request: 'Request', escalation: 'Escalation', info: 'Info', done: 'Done',
}

/** Where a sent message stands, for its status mark. Info and done have none. */
export function messageState(m: RoleMessage): { state: StatusState; label: string } | undefined {
  if (m.place !== 'sent') return
  const to = roleName(m.to_role)
  if (m.held === 'hourly' || m.held === 'hops' || m.held === 'failed') return { state: 'waiting', label: 'Read at its next turn' }
  if (m.held === 'gone') return { state: 'stopped', label: to + ' unavailable' }
  if (m.reply) return { state: 'done', label: 'Answered' }
  if (m.pending) return { state: 'waiting', label: 'Waiting for ' + to }
  if (m.woke) return { state: 'waiting', label: to + ' is on it' }
}

/** The Check in line for a message that woke no one: its receiver could not be woken, or its sender reached the hourly limit. */
export function stalledLine(w: MessageWait) {
  const [from, to] = w.roles.map(roleName)
  if (w.held === 'failed') return `The server could not wake ${to} for ${from}. ${to} reads “${w.subject}” at its next turn.`
  return `${from} already woke others ${w.limit} times this hour. ${to} reads “${w.subject}” at its next turn.`
}

/** `allow adm dev` typed in the ADM chat, exactly as the server parses it. */
export function allowCommand(text: string) {
  const line = text.trim()
  if (line.length > 32 || /[^\x20-\x7e]/.test(line)) return false
  return /^\/?allow +adm +dev\.?$/i.test(line)
}
