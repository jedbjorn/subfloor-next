import { test } from 'node:test'
import assert from 'node:assert/strict'
import { drainNotice, seatLabel, teamSizes } from '../src/team.ts'
import type { Seat } from '../src/api.ts'

const seat = (role: Seat['role'], lane: number, busy = false, state: Seat['state'] = 'open'): Seat => ({ role, lane, busy, state })
const small = [seat('PLN', 1), seat('DEV', 1, true), seat('DEV', 2, true), seat('REV', 1)]

test('modes give their seats', () => {
  assert.deepEqual(teamSizes.small, { PLN: 1, DEV: 2, REV: 1 })
  assert.deepEqual(teamSizes.large, { PLN: 2, DEV: 4, REV: 3 })
  assert.deepEqual(teamSizes.solo, { PLN: 1, DEV: 1, REV: 1 })
})

test('a smaller team says what drains and lets running work finish', () => {
  assert.equal(drainNotice({ seats: small }, 'solo'), 'DEV 2 finishes its work, then closes. Chats stay.')
  assert.equal(drainNotice({ seats: small }, 'small'), '')
  assert.equal(drainNotice({ seats: small }, 'large'), '')
  const large = [seat('PLN', 1), seat('PLN', 2, true), seat('DEV', 3, true), seat('DEV', 4), seat('REV', 2), seat('REV', 3)]
  assert.equal(drainNotice({ seats: large }, 'small'),
    'PLN 2 and DEV 3 finish their work, then close. Closes DEV 4, REV 2 and REV 3. Chats stay.')
})

test('chats name their seat only where the role has more than one', () => {
  assert.equal(seatLabel({ seats: small }, 'DEV', 2), 'DEV 2')
  assert.equal(seatLabel({ seats: small }, 'REV', 1), 'REV 1')
  assert.equal(seatLabel({ seats: small }, 'DEV', null), 'DEV')
  assert.equal(seatLabel({ seats: small }, 'ADM'), 'ADM')
})
