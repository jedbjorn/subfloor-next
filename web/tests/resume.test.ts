import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { jobLabel } from '../src/jobs.ts'
import { researchLabel } from '../src/research.ts'
import { resumeLine } from '../src/resume.ts'
import { runState } from '../src/statusMap.ts'

test('a turn that went on says so in one line, once', () => {
  const run = { status: 'complete', resume: null, resume_ms: null } as const
  assert.equal(resumeLine(run), '')
  assert.equal(resumeLine({ ...run, resume: 'restart' }), 'Resumed after a restart')
  assert.equal(resumeLine({ ...run, resume: 'sleep' }), 'Resumed after the computer slept')
  assert.equal(resumeLine({ ...run, resume: 'limit' }), 'Resumed after a usage limit')
  // Another model is the route's own line. A wait that never ended resumed nothing.
  assert.equal(resumeLine({ ...run, resume: 'limit', route_reason: 'fallback after limit' }), '')
  assert.equal(resumeLine({ ...run, resume: 'switch' }), '')
  assert.equal(resumeLine({ ...run, status: 'blocked', resume: 'limit', resume_ms: 1 }), '')
  assert.equal(resumeLine({ ...run, status: 'cancelled', resume: 'limit' }), '')
})

test('jobs and research show that they started over, and a paused turn is no failure', () => {
  const job = { id: 1, label: 'Check', state: 'succeeded', exit_code: 0, cancel_requested: false } as const
  assert.equal(jobLabel(job), 'Passed')
  assert.equal(jobLabel({ ...job, restarts: 1 }), 'Passed · Restarted')
  assert.equal(jobLabel({ ...job, state: 'lost', restarts: 3 }), 'Interrupted')
  assert.equal(researchLabel({ status: 'running', restarts: 1 }), 'Researching · Restarted')
  assert.equal(researchLabel({ status: 'queued', wait_until: 9 }), 'Paused · usage limit')
  assert.equal(runState('blocked', { held: true }), 'waiting')
})
