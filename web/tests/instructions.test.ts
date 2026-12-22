import { test } from 'node:test'
import assert from 'node:assert/strict'
import { instructionFile } from '../src/instructions.ts'

test('boot documents and skills are instruction files, other Markdown is not', () => {
  for (const name of ['AGENTS.md', 'skills/review/SKILL.md', 'claude.md', 'docs\\CLAUDE.local.md'])
    assert.equal(instructionFile(name), true, name)
  for (const name of ['notes.md', 'SKILLS.md', 'agents.md.txt', 'MY-AGENTS.md'])
    assert.equal(instructionFile(name), false, name)
})
