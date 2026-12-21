// The private repository uses GitHub's Markdown reader until a Pages site is available.
export function documentationUrl(base: string, path: string): string {
  if (!base.includes('/blob/main/')) return base + path
  if (path === 'guide/index.html' || path === 'index.html' || path === '') return base + 'docs/README.md'
  const match = /^help\/(admin|delivery|jobs|models|tailscale|workspace)\.html(#[a-z0-9-]+)?$/.exec(path)
  if (!match) throw Error('Unknown documentation page: ' + path)
  return base + 'docs/' + match[1] + '.md' + (match[2] ?? '')
}
