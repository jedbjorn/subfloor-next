import test from 'node:test'
import assert from 'node:assert/strict'
import { answerWords, cardLine, pages, plan, split, submission, submitLabel, type Question, type QuestionDraft } from '../src/questions.ts'

const make = (n: number, over: Partial<Question> = {}): Question => ({
  id: 'q' + n, number: n, role: 'PLN', conversation_id: 'here', list: 1, position: n, topic: '', question: 'Question ' + n + '?',
  options: [{ label: 'A', recommended: true }, { label: 'B' }], status: 'open', created_ms: n, ...over,
})
const many = (n: number) => Array.from({ length: n }, (_, i) => make(i + 1))
const draft = (over: Partial<QuestionDraft>): QuestionDraft => ({ comment: '', ...over })

test('five questions are one list, more come in pages of ten', () => {
  assert.deepEqual(pages(many(5)).map(p => p.length), [5])
  assert.deepEqual(pages(many(6)).map(p => p.length), [6])
  assert.deepEqual(pages(many(24)).map(p => p.length), [10, 10, 4])
})

test('a chat shows its latest list, and the open ones of the role’s other chats', () => {
  const all = [make(1, { status: 'answered' }), make(2, { list: 2, position: 1 }), make(3, { conversation_id: 'other' }),
    make(4, { conversation_id: undefined }), make(5, { conversation_id: 'other', status: 'answered' }), make(6, { role: 'DEV' })]
  const { here, earlier } = split(all, 'PLN', 'here')
  assert.deepEqual(here.map(q => q.id), ['q2'])
  assert.deepEqual(earlier.map(q => q.id), ['q4', 'q3'])
  // A new chat has none of its own.
  assert.deepEqual(split(all, 'PLN').here, [])
  assert.equal(split(all, 'PLN').earlier.length, 3)
})

test('Submit sends the section and puts off the rest, never an untouched earlier question', () => {
  const here = many(5), old = [make(8, { conversation_id: 'x' }), make(9, { conversation_id: 'x' })]
  assert.deepEqual(plan(here, old, {}), { send: [], defer: [] })
  const drafts = { q1: draft({ choice: 0 }), q2: draft({ way: 'agent' }), q3: draft({ comment: 'Neither' }), q4: draft({ way: 'defer', comment: 'Later' }) }
  const now = plan(here, old, drafts)
  assert.deepEqual([now.send.map(q => q.id), now.defer.map(q => q.id)], [['q1', 'q2', 'q3'], ['q4', 'q5']])
  assert.equal(submitLabel(now).text, 'Submit 3 · defer 2')
  // Touching an earlier one alone leaves this chat's list as it is.
  const one = plan(here, old, { q9: draft({ choice: 1 }) })
  assert.deepEqual([one.send.map(q => q.id), one.defer.length], [['q9'], 0])
  assert.equal(submitLabel(one).text, 'Submit')
  assert.equal(submitLabel(plan(here, old, { q8: draft({ way: 'defer' }) })).text, 'Defer 1')
})

test('a submission carries choice, comment, or that the agent decides', () => {
  const q = many(3)
  const body = submission([q[0], q[1]], [q[2]], { q1: draft({ choice: 1, comment: ' Soon ' }), q2: draft({ way: 'agent' }) }, 'here')
  assert.deepEqual(body.answers, [{ id: 'q1', choice: 1, comment: 'Soon' }, { id: 'q2', agent: true, comment: '' }])
  assert.deepEqual(body.defer, [{ id: 'q3', comment: '' }])
  assert.equal(body.conversation, 'here')
})

test('an answer reads as the choice, or who decides', () => {
  assert.equal(answerWords(make(1, { status: 'answered', choice: 1 })), 'B')
  assert.equal(answerWords(make(1, { status: 'answered', handed_back: true })), 'PLN decides: A')
  assert.equal(answerWords(make(1, { status: 'answered', comment: 'Mine' })), '')
  const item = { id: 'q1', number: 1, topic: '', question: '?' }
  assert.equal(cardLine({ ...item, way: 'answer', answer: 'B', comment: 'Soon' }, 'PLN'), 'B · Soon')
  assert.equal(cardLine({ ...item, way: 'agent' }, 'OPS'), 'DevOps decides')
})
