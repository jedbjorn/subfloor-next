// A project's absolute rules and what is left of its own instruction files
// (src/rules.rs, src/project_guidance.rs). Any admin's save counts at once.
import { api } from './api.ts'

export interface ProjectRule {
  id: string
  body: string
  /** An agent's wording. It is no rule until an admin saves it. */
  proposed: boolean
  /** None in a project with one member. */
  changed_by: string | null
  changed_at: string
}

export const loadRules = (project: string, signal?: AbortSignal) =>
  api<{ rules: ProjectRule[] }>('/projects/' + project + '/rules', undefined, signal)

/** Instruction files nobody has gone through yet. Admins only. */
export const loadFiles = (project: string, signal?: AbortSignal) =>
  api<{ files: string[] }>('/projects/' + project + '/instruction-files', undefined, signal)

/** "A", "A and B", "A, B and C". */
export function listed(names: string[]) {
  return names.length < 2 ? names.join('') : names.slice(0, -1).join(', ') + ' and ' + names.at(-1)
}

/** What REV is asked about a rule that was just saved. */
export const checkPrompt = (rule: string) =>
  'Check what is already in this project against this project rule, and say where it does not hold yet:\n\n' + rule
