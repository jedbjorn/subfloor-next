import type { CommandMode, RunCommands } from './api'

// Command access for agents (src/commands.rs): exactly two modes.
export const commandModes: { value: CommandMode; label: string }[] = [
  { value: 'approve', label: 'Approve for me' },
  { value: 'full', label: 'Full access' },
]

export const commandNames: Record<CommandMode, string> = { approve: 'Approve for me', full: 'Full access' }

export const commandHints: Record<CommandMode, string> = {
  approve: 'Agents run commands themselves. Risky ones come to you in Check in.',
  full: 'Agents run any command without asking. Credentials stay hidden.',
}

/** The run detail: the mode, and YOLO when a sprint forced Full access. */
export function commandLabel(commands: RunCommands | null | undefined) {
  if (!commands) return ''
  return commandNames[commands.mode] + (commands.source === 'yolo' ? ' · YOLO sprint' : '')
}
