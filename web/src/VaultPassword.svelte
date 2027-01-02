<script lang="ts">
  import HelpLink from './HelpLink.svelte'
  import { onMount } from 'svelte'
  import Copy from '@lucide/svelte/icons/copy'
  import Printer from '@lucide/svelte/icons/printer'
  import { Button, Dialog, Field } from './lib/ui'
  import { api, message } from './api'
  import { askedGroup, code as newCode, COPIED, copySecret, sameGroup, suggestion } from './vaultPassword'

  // One way for set, change, recover and start over: the new password, its
  // recovery code, and one group of the code typed back.
  let { mode, later, close, done }: {
    mode: 'set' | 'change' | 'recover' | 'reset'
    /** Go on without one for now. */
    later?: () => void
    close: () => void
    /** `kept`: where the replaced key file went. */
    done: (kept: string | null, keptReadable: boolean) => void
  } = $props()

  const TITLES = { set: 'Set a password', change: 'Change password', recover: 'Use recovery code', reset: 'Reset vault key' }
  const code = newCode()
  const groups = code.split('-')
  let step = $state<'password' | 'code' | 'check'>('password')
  let old = $state('')
  let confirm = $state('')
  let password = $state('')
  let asked = $state(askedGroup())
  let group = $state('')
  let notice = $state('')
  let error = $state('')
  let busy = $state(false)
  let length = $derived([...password].length)

  onMount(async () => {
    try {
      const words = await suggestion()
      if (!password) password = words
    } catch { /* The person types one. */ }
  })

  function leave() { if (!busy) close() }
  async function copy() {
    error = ''
    try {
      await copySecret(code)
      notice = COPIED
    } catch (e) { error = message(e) }
  }
  async function next(e: SubmitEvent) {
    e.preventDefault()
    error = ''
    notice = ''
    if (step === 'password') {
      step = 'code'
    } else if (step === 'code') {
      asked = askedGroup()
      group = ''
      step = 'check'
    } else if (!sameGroup(group, groups[asked - 1])) {
      error = 'That is not group ' + asked + '. Look at the code you saved.'
    } else {
      busy = true
      try {
        const body = { password, code }
        const answer = mode === 'reset'
          ? await api<{ kept: string | null, kept_readable: boolean }>('/vault/reset', { ...body, confirm })
          : await api<{ kept?: null, kept_readable?: false }>('/vault/password', { ...body,
            ...(mode === 'change' ? { current: old } : mode === 'recover' ? { recovery: old } : {}) })
        busy = false
        done(answer.kept ?? null, answer.kept_readable ?? false)
      } catch (e) {
        error = message(e)
        step = 'password'
      } finally { busy = false }
    }
  }
</script>

<Dialog title={TITLES[mode]} close={leave}>
  <form class="fields" onsubmit={next} autocomplete="off">
    {#if step === 'password'}
      {#if mode === 'change'}
        <Field label="Password until now"><input bind:value={old} type="password" required autocomplete="current-password" spellcheck="false" data-focus/></Field>
      {:else if mode === 'recover'}
        <Field label="Recovery code"><input class="mono" bind:value={old} required autocomplete="off" autocapitalize="characters" spellcheck="false" placeholder="SFK1-…" data-focus/></Field>
      {:else if mode === 'reset'}
        <p>Reset deletes every stored value and keeps names and notes. Add the values again with Rotate. <HelpLink page="workspace" section="the-vaults-password" label="What a vault reset does"/></p>
        <Field label="Type reset to confirm"><input bind:value={confirm} autocomplete="off" data-focus/></Field>
      {/if}
      <Field label={mode === 'set' ? 'Password' : 'New password'} hint="At least 16 characters. Asked once after this computer starts.">
        <input bind:value={password} required autocomplete="new-password" autocapitalize="off" spellcheck="false" data-focus={mode === 'set' ? '' : undefined}/>
      </Field>
    {:else if step === 'code'}
      <p>Save this recovery code. It opens the vault if you forget the password. Keep it away from this computer.</p>
      <div class="code-sheet" role="group" aria-label="Recovery code">
        <strong>Subfloor recovery code</strong>
        <code>{#each groups as part, i (i)}<span>{part}{i < groups.length - 1 ? '-' : ''}</span>{/each}</code>
      </div>
      <div class="row wrap">
        <Button type="button" size="sm" onclick={copy}><Copy size={14}/>Copy</Button>
        <Button type="button" size="sm" onclick={() => print()}><Printer size={14}/>Print</Button>
      </div>
      {#if notice}<p role="status" class="page-note">{notice}</p>{/if}
    {:else}
      <Field label={'Type group ' + asked + ' of the recovery code'} hint="Groups are the parts between the dashes. SFK1 is group 1.">
        <!-- svelte-ignore a11y_autofocus -->
        <input class="mono" bind:value={group} required maxlength="8" autocomplete="off" autocapitalize="characters" spellcheck="false" autofocus/>
      </Field>
    {/if}
    {#if error}<p role="alert" class="alert">{error}</p>{/if}
    <div class="actions">
      {#if step === 'password'}
        {#if later}<Button type="button" onclick={later}>Not now</Button>
        {:else}<Button type="button" onclick={leave}>Cancel</Button>{/if}
        <Button type="submit" variant={mode === 'reset' ? 'danger' : 'primary'}
          disabled={length < 16 || (mode === 'reset' ? confirm !== 'reset' : mode !== 'set' && !old)}>Next</Button>
      {:else}
        <Button type="button" disabled={busy} onclick={() => { error = ''; step = step === 'check' ? 'code' : 'password' }}>Back</Button>
        <Button type="submit" variant={mode === 'reset' && step === 'check' ? 'danger' : 'primary'} disabled={busy}>
          {step === 'code' ? 'I saved it' : busy ? 'Saving…' : mode === 'reset' ? 'Reset key' : 'Save password'}
        </Button>
      {/if}
    </div>
  </form>
</Dialog>

<style>
  p { font-size: 13px }
  .code-sheet { border: 1px solid var(--line-2); border-radius: 9px; padding: 14px 16px; background: var(--raised) }
  .code-sheet strong { display: none }
  code { display: grid; grid-template-columns: repeat(auto-fill, minmax(5.2ch, 1fr)); gap: 6px 10px; font-size: 16px; user-select: all }
  .mono { font-family: var(--mono) }
  /* Print: the code alone, never the password or the page behind. */
  @media print {
    :global(body:has(.code-sheet) *) { visibility: hidden }
    :global(.code-sheet), .code-sheet :global(*) { visibility: visible }
    .code-sheet { position: fixed; inset: 0; border: 0; background: none; color: #000 }
    .code-sheet strong { display: block; margin-bottom: 12px }
  }
</style>
