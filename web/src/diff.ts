export type Change = {
  path: string
  added: number
  removed: number
  lines: Array<{ text: string; type: 'add' | 'remove' | 'hunk' | 'context' }>
}

// Keep non-hunk lines, including git mode changes, rename and binary notices.
export function parseDiff(patch: string) {
  const files: Change[] = []
  let file: Change | undefined
  let inHunk = false
  for (const text of patch.replace(/\n$/, '').split('\n')) {
    if (!file || text.startsWith('diff --git ')) {
      file = { path: text.match(/^diff --git .* b\/(.*)$/)?.[1] ?? 'Patch', added: 0, removed: 0, lines: [] }
      files.push(file)
      inHunk = false
    }
    if (!inHunk && text.startsWith('+++ b/')) file.path = text.slice(6)
    if (!inHunk && text.startsWith('--- a/')) file.path = text.slice(6)
    const hunk = text.startsWith('@@')
    if (hunk) inHunk = true
    const type = hunk ? 'hunk' : inHunk && text.startsWith('+') ? 'add' :
      inHunk && text.startsWith('-') ? 'remove' : 'context'
    if (type === 'add') file.added++
    if (type === 'remove') file.removed++
    file.lines.push({ text, type })
  }
  return files
}
