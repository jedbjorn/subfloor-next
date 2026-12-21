export function matches(query: string, ...parts: (string | undefined)[]) {
  return parts.join(' ').toLowerCase().includes(query.trim().toLowerCase())
}

// Prefer an agent’s closing question in the compact inbox. The API returns
// only the start and end of long answers, so keep the lead for other previews.
export function chatPreview(input: string) {
  const clean = input
    .replace(/!?\[([^\]\n]*)\]\([^\n)]*\)/g, '$1')
    .replace(/^[\t ]{0,3}(?:#{1,6}|>|[-+*])\s+/gm, '')
    .replace(/\*\*|__|`/g, '')
    .trim()
  const lead = clean.split('\n…\n')[0]
  const last = clean.split(/(?<=[.!?])\s+|\n+/).at(-1)
  if (last && /[?？]$/.test(last) && !clean.endsWith('\n…\n' + last)) return last
  return lead.replace(/\s+/g, ' ')
}
