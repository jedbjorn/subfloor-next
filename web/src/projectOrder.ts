import { store, stored } from './storage'

// Stars and the last use of each project belong to this device, by user.
export const starredProjects = (user: string) => stored<string[]>('sf-stars/' + user, [])
export const storeStarred = (user: string, ids: string[]) => store('sf-stars/' + user, ids)
/** The person chose this project here, opened a link to it, or sent something in it. */
export const used = (user: string, project: string) =>
  store('sf-used/' + user, { ...stored('sf-used/' + user, {}), [project]: Date.now() })

/** Starred first, the last used first in each group. Unused ones follow, newest added first.
    `projects` come oldest added first. */
export function ordered<T extends { id: string }>(user: string, projects: T[], starred: string[]) {
  const at = stored<Record<string, number>>('sf-used/' + user, {})
  return [...projects].reverse().sort((a, b) =>
    Number(starred.includes(b.id)) - Number(starred.includes(a.id)) || (at[b.id] ?? 0) - (at[a.id] ?? 0))
}
