import { devSetup } from './devSetup.svelte'
import { ops } from './ops.svelte'
import { workspace as ws } from './workspace.svelte'

const words = 'textarea, input:not([type]), input[type=text], input[type=password], input[type=url], input[type=email], input[type=number]'

/** Whether loading the page again could lose a draft, an open form or an answer on its way. */
export function unsent() {
  return Object.values(ws.drafts).some(d => d.prompt || d.busy) || Object.keys(ws.pending).length > 0 ||
    !!ws.questionDraft || ops.unsent || !!devSetup.paused || !!document.querySelector('dialog[open]') ||
    [...document.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>(words)].some(field => field.value.trim())
}
