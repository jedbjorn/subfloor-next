/** The rows a click toggles: just `id`, or with Shift everything between the last click and it. */
export function clicked(ids: string[], anchor: string | undefined, id: string, shift: boolean) {
  const from = ids.indexOf(anchor ?? '')
  const to = ids.indexOf(id)
  if (!shift || from < 0 || to < 0) return [id]
  return ids.slice(Math.min(from, to), Math.max(from, to) + 1)
}
