// What the question panel does, without a screen: which questions make a
// section, what Submit sends, and what an answer reads as.

export interface QuestionOption { label: string; description?: string; recommended?: boolean }

export interface Question {
  id: string
  /** What agents call it: Q57. */
  number: number
  /** Counts up when an agent rewrites it. An answer names the one it was given to. */
  version: number
  project_id?: string
  role: string
  /** The chat that asked, unless it is deleted. */
  conversation_id?: string
  chat?: string
  run_id?: string
  list: number
  position: number
  topic: string
  question: string
  options: QuestionOption[]
  /** The text before the agent replaced it. */
  was?: string
  status: 'open' | 'answered' | 'deferred' | 'withdrawn'
  choice?: number
  comment?: string
  handed_back?: boolean
  /** Why the agent withdrew it. */
  reason?: string
  /** The agent went on without it; an answer is a correction. */
  missed?: boolean
  flag?: { id: string; number: number; resolved: boolean }
  /** An agent has what was sent back. */
  delivered?: boolean
  created_ms: number
  closed_ms?: number
}

/** What the person has put in and not sent. */
export interface QuestionDraft { choice?: number; comment: string; way?: 'agent' | 'defer'; project?: string; version?: number }

/** The draft for a question as it reads now. A pick made on an earlier wording is gone; the person's own words stay. */
export function current(q: Pick<Question, 'version'>, d?: QuestionDraft): QuestionDraft | undefined {
  if (!d || d.version === q.version) return d
  return d.comment ? { comment: d.comment, project: d.project, version: q.version } : undefined
}

/** Part of a turn: what the person sent back. */
export interface AnswerCard {
  id: string
  place: 'live' | 'woke' | 'read'
  /** The agent took it in. */
  delivered: boolean
  created_ms: number
  items: AnswerItem[]
}
export interface AnswerItem {
  id: string; number: number; topic: string; question: string
  way: 'answer' | 'agent' | 'defer'
  answer?: string; comment?: string; flag?: number
}

export const roleName = (role: string) => role === 'OPS' ? 'DevOps' : role
export const plural = (n: number, word: string) => n + ' ' + word + (n === 1 ? '' : 's')

/** Up to this many questions are one list; more come in pages. */
const short = 5
const page = 10

/** The questions an agent asked together. */
export const listOf = (q: Question) => [q.conversation_id, q.run_id, q.list].join('/')

/** The questions of this chat's latest list, and the open ones of the role's other chats. */
export function split(all: Question[], role: string, chat?: string) {
  const own = all.filter(q => q.role === role)
  const here = chat ? own.filter(q => q.conversation_id === chat) : []
  const list = Math.max(0, ...here.map(q => q.list))
  const earlier = own.filter(q => (!chat || q.conversation_id !== chat) && q.status === 'open')
  // The newest list first, each in the order it was asked.
  const asked = new Map<string, number>()
  for (const q of earlier) asked.set(listOf(q), Math.max(asked.get(listOf(q)) ?? 0, q.created_ms))
  return {
    here: here.filter(q => q.list === list).sort((a, b) => a.position - b.position),
    earlier: earlier.sort((a, b) => asked.get(listOf(b))! - asked.get(listOf(a))! ||
      listOf(a).localeCompare(listOf(b)) || a.position - b.position),
  }
}

export function pages(here: Question[]): Question[][] {
  if (here.length <= short) return [here]
  return Array.from({ length: Math.ceil(here.length / page) }, (_, i) => here.slice(i * page, (i + 1) * page))
}

export const touched = (d?: QuestionDraft) => !!d && (!!d.way || d.choice !== undefined || !!d.comment.trim())
export const answered = (d?: QuestionDraft) => !!d && (d.way === 'agent' ||
  (d.way !== 'defer' && (d.choice !== undefined || !!d.comment.trim())))

/**
 * What Submit does now. It sends the section: the short list, or one page.
 * What is not answered there is put off. Questions from earlier chats go
 * along only when the person touched them.
 */
export function plan(section: Question[], earlier: Question[], drafts: Record<string, QuestionDraft>) {
  const open = section.filter(q => q.status === 'open')
  const old = earlier.filter(q => q.status === 'open' && touched(drafts[q.id]))
  const mine = open.some(q => touched(drafts[q.id]))
  const all = [...(mine ? open : []), ...old]
  return { send: all.filter(q => answered(drafts[q.id])), defer: all.filter(q => !answered(drafts[q.id])) }
}

/** The button says what it will do before it does it. */
export function submitLabel({ send, defer }: { send: unknown[]; defer: unknown[] }) {
  const flags = ': a low-priority flag each'
  if (!defer.length) return { text: 'Submit', name: send.length ? 'Submit ' + plural(send.length, 'answer') : 'Submit' }
  if (!send.length) return { text: 'Defer ' + defer.length, name: 'Defer ' + plural(defer.length, 'question') + flags }
  return { text: 'Submit ' + send.length + ' · defer ' + defer.length,
    name: 'Submit ' + plural(send.length, 'answer') + ' and defer ' + defer.length + flags }
}

/** The body of a submission. */
export function submission(send: Question[], defer: Question[], drafts: Record<string, QuestionDraft>, conversation?: string) {
  const comment = (q: Question) => drafts[q.id]?.comment.trim() ?? ''
  return {
    id: crypto.randomUUID(), conversation: conversation ?? null,
    answers: send.map(q => drafts[q.id].way === 'agent'
      ? { id: q.id, version: q.version, agent: true, comment: comment(q) }
      : { id: q.id, version: q.version, choice: drafts[q.id].choice ?? null, comment: comment(q) }),
    defer: defer.map(q => ({ id: q.id, version: q.version, comment: comment(q) })),
  }
}

/** A settled question's answer in words. */
export function answerWords(q: Question) {
  if (!q.handed_back) return q.choice === undefined ? '' : q.options[q.choice]?.label ?? ''
  const pick = q.options.find(o => o.recommended)
  return roleName(q.role) + ' decides' + (pick ? ': ' + pick.label : '')
}

/** One line of the card in the chat. */
export function cardLine(item: AnswerItem, role: string) {
  const first = item.way === 'agent' ? roleName(role) + ' decides' : item.answer
  return [first, item.comment].filter(Boolean).join(' · ')
}

/** What a put-off question's flag says besides the question: its title has that, the row its role and date, Answer the choices. */
export function flagWords(body: string, q: Question) {
  const said = (line: string) => /^Question from \S+ on \d{4}-\d\d-\d\d\.$/.test(line) ||
    q.options.some((o, i) => line.startsWith((i + 1) + '. ' + o.label))
  return body.split('\n').filter(line => !said(line)).join('\n').trim()
}
