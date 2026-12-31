import type { JobSummary, Run, Status } from './api'

export function sprintStatus(sprint: Run): Status {
  if (sprint.job_followup) {
    const { status, job_wake } = sprint.job_followup
    if (status !== 'complete' && status !== 'verified') return status
    return job_wake === 'pending' ? 'running' : job_wake === 'skipped' ? 'blocked' : status
  }
  if (sprint.status === 'queued' || sprint.status === 'running') return sprint.status
  if (sprint.job_wake === 'pending' || sprint.timing?.steps.some(s => s.stage === 'jobs' && s.state === 'active')) return 'running'
  if (sprint.job_wake === 'skipped' && (sprint.status === 'complete' || sprint.status === 'verified')) return 'blocked'
  return sprint.status
}

export function jobLabel(job: JobSummary) {
  if (job.state === 'running' && job.cancel_requested) return 'Stopping…'
  return state(job) + (job.restarts && job.state !== 'lost' ? ' · Restarted' : '')
}

function state(job: JobSummary) {
  if (job.state === 'failed' && job.exit_code !== null) return 'Exit ' + job.exit_code
  return {
    queued: 'Queued', running: 'Running', succeeded: 'Passed', cancelled: 'Cancelled',
    failed: 'Failed', timed_out: 'Timed out', lost: 'Interrupted',
  }[job.state]
}

export const wakeLabel = {
  off: undefined,
  pending: 'Continues once this turn and its jobs finish.',
  queued: 'Automatic follow-up',
  skipped: 'The agent gets the results with your next message.',
}
