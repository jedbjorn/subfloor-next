/** A boot document or skill: instructions a harness reads from disk in its
 *  own standard format. Shown as plain text, never through MD Converter. The
 *  same rule as `instruction_file` in `src/markdown.rs`. */
export function instructionFile(name: string) {
  const base = name.split(/[/\\]/).pop()!.toLowerCase()
  return ['agents.md', 'agents.override.md', 'claude.md', 'claude.local.md', 'gemini.md', 'skill.md'].includes(base)
}
