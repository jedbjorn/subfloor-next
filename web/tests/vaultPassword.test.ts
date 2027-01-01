import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { askedGroup, code, phrase, sameGroup, type Random } from '../src/vaultPassword.ts'

const words = readFileSync(new URL('../src/eff-large-wordlist.txt', import.meta.url), 'utf8').trim().split('\n')
const draws = (...bytes: number[]): Random => out => { for (let i = 0; i < out.length; i++) out[i] = bytes.shift()! }

test('five words, each as likely as any other', () => {
  assert.equal(words.length, 7776)
  assert.equal(new Set(words).size, 7776)
  assert(words.every(w => /^[a-z-]{3,9}$/.test(w)))
  // 62208 is the first number past the last full round: drawn again.
  const from = (n: number) => [n >> 8, n & 255]
  const picked = phrase(words, draws(...[0, 7775, 62208, 65535, 62207, 7776, 1].flatMap(from)))
  assert.equal(picked, [words[0], words[7775], words[7775], words[0], words[1]].join(' '))
  assert(phrase(words).length >= 16)
})

test('the code is the one the server reads', () => {
  // The same bytes as the test code in src/vault/code.rs.
  assert.equal(code(draws(...Array.from({ length: 20 }, (_, i) => i))), 'SFK1-000G-40R4-0M30-E209-185G-R38E-1W81-24GK-4GYN')
  assert.match(code(draws(...Array(20).fill(255))), /^SFK1(-ZZZZ){8}-[0-9A-HJKMNP-TV-Z]{4}$/)
  assert.notEqual(code(), code())
})

test('one group is typed back', () => {
  const groups = code().split('-')
  for (let i = 0; i < 200; i++) assert(groups[askedGroup() - 1]?.length === 4)
  assert.equal(askedGroup(draws(255, 252, 251)), 2 + 251 % 9)
  assert(sameGroup(' r38e ', 'R38E') && sameGroup('OoiL', '0011') && !sameGroup('R38', 'R38E'))
})
