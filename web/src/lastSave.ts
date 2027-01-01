// What a form sends when its record moved on while it was open. The last save
// wins for what the person changed in it, and only for that.

export const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

/** One choice is kept whole: it is the person's when they changed it. */
export const chosenOver = <T>(opened: T, form: T, live: T) => same(opened, form) ? live : form

type Row = unknown
/** What a row is called: a check goes by its label, the rest by what it is. */
const name = (row: Row) => JSON.stringify((row as { label?: string }).label ?? row)
const plain = (value: unknown): value is object => !!value && typeof value === 'object' && !Array.isArray(value)

/** What was added, changed, removed or put in another order goes into the list as it is now. */
function rows(opened: Row[], form: Row[], live: Row[]): Row[] {
  const find = (list: Row[], row: Row) => list.find(r => name(r) === name(row))
  const order = (list: Row[], other: Row[]) => list.filter(r => find(other, r)).map(name)
  const wanted = (row: Row) => same(find(opened, row), find(form, row)) ? find(live, row) : find(form, row)
  const moved = !same(order(opened, form), order(form, opened))
  const [first, then] = moved ? [form, live] : [live, form]
  return [...first, ...then.filter(row => !find(first, row))].flatMap(row => wanted(row) ?? [])
}

/**
 * The record to save: `opened` is what the form was filled with, `form` what it
 * holds now, `live` the record as it is now. All three have the same fields.
 */
export function merged<T>(opened: T, form: T, live: T): T {
  if (same(form, live)) return form
  if (same(opened, form)) return live
  if (same(opened, live)) return form
  if (Array.isArray(opened) && Array.isArray(form) && Array.isArray(live)) return rows(opened, form, live) as T
  if (plain(opened) && plain(form) && plain(live)) {
    return Object.fromEntries(Object.keys(form).map(key =>
      [key, merged(opened[key as keyof T], form[key as keyof T], live[key as keyof T])])) as T
  }
  // What was written below a text meanwhile, such as an answer on a flag, stays below the new one.
  if (typeof opened === 'string' && typeof form === 'string' && typeof live === 'string') {
    const below = (text: string) => !!text.trim() && live.startsWith(text.trimEnd() + '\n')
    // Saved once already, and the answer came after that.
    if (form.length > opened.length && below(form)) return live
    if (below(opened)) return form.trimEnd() + live.slice(opened.trimEnd().length) as T
    // The same for a shorter one, unless the person took lines away from the end: theirs is the later save.
    if (below(form) && !opened.startsWith(form.trimEnd() + '\n')) return live
  }
  return form
}

/** A flag's text. An answer on one that had none yet stays below the first words of the person. */
export function mergedBody(opened: string, form: string, live: string) {
  const body = merged(opened, form, live)
  return !opened && form && live && body !== live ? form + '\n\n' + live : body
}

/** A list that may not end up empty: then it is as the form has it. */
export const filled = <T>(list: T[], form: T[]) => list.length ? list : form

/** A value with where it is set: who changes the value sets it here, also when it was reset elsewhere. */
export function mergedPart<T extends { value: unknown; source: unknown }>(opened: T, form: T, live: T): T {
  const part = merged(opened, form, live)
  return same(opened.value, form.value) ? part : { ...part, source: form.source }
}
