// The vault's suggested password and its recovery code. Both are made here in
// the browser, from its cryptographic random source, and only ever go to the
// server, in the body of the request that sets them: no answer carries one.

export type Random = (bytes: Uint8Array<ArrayBuffer>) => void
const browser: Random = bytes => { crypto.getRandomValues(bytes) }

/** Five words from the list (7776 words, so 64 bits). */
export function phrase(words: string[], random: Random = browser): string {
  // Numbers past the last full round are drawn again, so that every word is as likely.
  const fair = 65536 - 65536 % words.length
  const draw = new Uint8Array(2)
  const picked: string[] = []
  while (picked.length < 5) {
    random(draw)
    const n = draw[0] << 8 | draw[1]
    if (n < fair) picked.push(words[n % words.length])
  }
  return picked.join(' ')
}

export async function suggestion(): Promise<string> {
  const { default: list } = await import('./eff-large-wordlist.txt?raw')
  return phrase(list.trim().split('\n'))
}

const ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
/** The largest prime below 2^20, as in src/vault/code.rs. */
const CHECK = 1_048_573

/** Ten groups: SFK1, 160 random bits, and the group that catches a slip. */
export function code(random: Random = browser): string {
  const bytes = new Uint8Array(20)
  random(bytes)
  let digits = '', bits = 0, held = 0, check = 0
  for (const byte of bytes) {
    check = (check * 256 + byte) % CHECK
    bits = bits << 8 | byte
    for (held += 8; held >= 5; held -= 5) digits += ALPHABET[bits >> held - 5 & 31]
    bits &= (1 << held) - 1
  }
  for (const shift of [15, 10, 5, 0]) digits += ALPHABET[check >> shift & 31]
  return 'SFK1-' + digits.match(/.{4}/g)!.join('-')
}

/** Typed by hand: case and spaces do not matter, O is 0, I and L are 1. */
export const sameGroup = (typed: string, group: string) =>
  typed.trim().toUpperCase().replaceAll('O', '0').replace(/[IL]/g, '1') === group

/** One of the nine groups after SFK1, counted from 2 as a person counts them. */
export function askedGroup(random: Random = browser): number {
  const draw = new Uint8Array(1)
  do random(draw); while (draw[0] >= 252)
  return 2 + draw[0] % 9
}

let clearing: ReturnType<typeof setTimeout> | undefined
/** Copy a secret, and take it off the clipboard again after 30 seconds. */
export async function copySecret(text: string) {
  await navigator.clipboard.writeText(text)
  clearTimeout(clearing)
  // Best effort: browsers may refuse to read the clipboard back.
  clearing = setTimeout(async () => {
    try { if (await navigator.clipboard.readText() === text) await navigator.clipboard.writeText('') } catch { /* keep */ }
  }, 30_000)
}
export const COPIED = 'Copied. The clipboard is cleared after 30 seconds if it still holds the value.'
