import assert from 'node:assert/strict'
import { test } from 'node:test'
import { teamStages, workDetail, type TeamWork } from '../src/teammates.ts'

const work: TeamWork = {
  by: 'ana@example.com', kind: 'mini-sprint', stage: 'review', started_at: '2020-01-02T14:02:00Z',
  feature: { id: 'a', number: 4, title: 'Sign in' },
}

test('a teammate’s work says its kind, feature and stage', () => {
  assert.match(workDetail(work), /^Mini-sprint · Feature #4 · Sign in · In review · started ./)
  assert.match(workDetail(work, false), /^Mini-sprint · In review · started /)
  // Without a feature it says no more than its kind.
  assert.match(workDetail({ ...work, kind: 'build', stage: 'waiting', feature: null }), /^Quick fix · Waiting on them · started /)
  assert.equal(teamStages.review.state, 'review')
})
