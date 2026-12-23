import type { JobSummary, Run, Status } from './api'

export function sprintStatus(sprint: Run): Status {
  if (sprint.job_followup) return sprint.job_followup.status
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
  off: 'No follow-up requested',
  pending: 'DEV will continue once this turn and its jobs finish.',
  queued: 'DEV follow-up requested',
  skipped: 'Follow-up skipped. Check the results before continuing.',
}
