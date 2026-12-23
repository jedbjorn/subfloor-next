// The project's team: Solo, Small team or Large team, and the seats each mode gives.
// A seat is a numbered lane of a role, such as DEV 2. ADM is one per project and not a seat.
import type { Mode, Project, Role, Seat, SeatRole } from './api.ts'

export const teamSizes: Record<Mode, Record<SeatRole, number>> = {
  solo: { PLN: 1, DEV: 1, REV: 1 },
  small: { PLN: 1, DEV: 2, REV: 1 },
  large: { PLN: 2, DEV: 4, REV: 3 },
}
export const modeNames: Record<Mode, string> = { solo: 'Solo', small: 'Small team', large: 'Large team' }
/** The counts beside each choice, in a few words. */
export const modeSeats: Record<Mode, string> = {
  solo: 'PLN · DEV · REV reviews',
  small: '1 PLN · 2 DEV · 1 REV',
  large: '2 PLN · 4 DEV · 3 REV',
}

export function seatName(seat: Pick<Seat, 'role' | 'lane'>) {
  return seat.role + ' ' + seat.lane
}

/** DEV 2 where the role has more than one seat, else just the role. */
export function seatLabel(project: Pick<Project, 'seats'>, role: Role, lane?: number | null) {
  const seats = project.seats?.filter(s => s.role === role) ?? []
  return lane && seats.length > 1 ? role + ' ' + lane : role
}

function list(names: string[]) {
  return names.length < 2 ? names.join('') : names.slice(0, -1).join(', ') + ' and ' + names.at(-1)
}

/** What a switch to `mode` drains: seats with work finish it first, idle ones close at once. */
export function drainNotice(project: Pick<Project, 'seats'>, mode: Mode) {
  const leaving = (project.seats ?? []).filter(s => s.lane > teamSizes[mode][s.role])
  const busy = leaving.filter(s => s.busy).map(seatName)
  const idle = leaving.filter(s => !s.busy).map(seatName)
  const parts = []
  if (busy.length) parts.push(list(busy) + (busy.length > 1 ? ' finish their work, then close.' : ' finishes its work, then closes.'))
  if (idle.length) parts.push('Closes ' + list(idle) + '.')
  if (parts.length) parts.push('Chats stay.')
  return parts.join(' ')
}
