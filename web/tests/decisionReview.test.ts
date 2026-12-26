import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  combineSuggestions, filing, initialDraft, reviewLabel, selectionIssue, targets, wordingIssue,
  type ReviewItem, type Suggestion,
} from '../src/decisionReview.ts'

const history = { id: 'h', number: 5, title: 'History' }
const inbox = { id: 'i', number: 3, title: 'Inbox' }
const decision: ReviewItem = {
  id: 'a', number: 1, title: 'Archive finished chats.', body: 'Archive finished chats.\n\nAvoid clutter.',
  status: 'active', later: false, stream: 'Chats', features: [history], replaces: [], revision: 'r1',
}
const proposal: ReviewItem = {
  ...decision, id: 'b', number: 7, status: 'proposed', features: [inbox, history], stream: null,
  title: 'Keep unread chats open.', body: 'Keep unread chats open.\n\nUnseen work stays visible.',
  review: [{ number: 1, relation: 'exception' }], replaces: [decision],
}

test('include all original terms and reasons once, from oldest to newest', () => {
  const sources = [proposal, decision, { ...decision, id: 'd', number: 2 }]
  assert.equal(initialDraft(sources, false), decision.body + '\n\n' + proposal.body)
  assert.equal(initialDraft(sources, true), '')
  assert.deepEqual(targets(proposal), [1])
  assert.deepEqual(targets({ ...proposal, replaces: [{ ...decision, number: 9 }] }), [1, 9])
})

test('an exception alone can stay separate but cannot replace the original', () => {
  assert.equal(wordingIssue([proposal], false, proposal.body), '')
  assert.ok(wordingIssue([proposal, decision], false, proposal.body.toUpperCase().replaceAll(' ', '\n')))
  assert.ok(wordingIssue([proposal], true, proposal.body))
  assert.ok(wordingIssue([proposal, decision], true, proposal.body + '\n' + decision.body))
  assert.equal(wordingIssue([proposal, decision], true, 'Archive finished chats once seen.'), '')
})

test('show the union of features, clear differing named streams and never combine Later with now', () => {
  assert.deepEqual(filing([decision, proposal]), { features: [inbox, history], stream: 'Chats', mixed: false, later: false })
  assert.equal(filing([{ ...proposal, stream: 'Home' }, decision]).stream, null)
  assert.equal(reviewLabel('later'), 'For later')
  assert.match(selectionIssue([decision, { ...proposal, later: true }]), /keep the proposal separate or change Later under Filing/i)
  assert.ok(selectionIssue(Array(25).fill(decision)))
  assert.equal(selectionIssue(Array(24).fill(decision)), '')
})

test('prefer a conflict warning to overlap and keep proposal reviews intact', () => {
  const local: Suggestion = { source: 'local', kind: 'related', numbers: [7, 1] }
  const conflict: Suggestion = { source: 'jev', kind: 'conflicts', numbers: [1, 7] }
  const pending: Suggestion = { source: 'proposal', kind: 'refines', numbers: [7, 1] }
  const stale: Suggestion = { source: 'local', kind: 'stale', numbers: [1] }
  const same: Suggestion = { source: 'jev', kind: 'same', numbers: [7, 1] }
  assert.deepEqual(combineSuggestions([local, stale, conflict, same]), [conflict, stale])
  assert.deepEqual(combineSuggestions([pending, conflict]), [pending])
})
