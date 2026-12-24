<script lang="ts">
  import Archive from '@lucide/svelte/icons/file-archive'
  import File from '@lucide/svelte/icons/file'
  import FileText from '@lucide/svelte/icons/file-text'
  import Film from '@lucide/svelte/icons/film'
  import { look } from './attach.svelte'

  // A file by its name; a plain sheet when nobody reads it.
  let { name, unread = false, size = 18 }: { name: string; unread?: boolean; size?: number } = $props()
  const icons = { archive: Archive, film: Film, file: File, text: FileText }
  let Icon = $derived(icons[look(name, unread)])
</script>

<Icon {size} class="file-icon"/>

<style>
  :global(.file-icon) { color: var(--dim); justify-self: center; flex: none }
</style>
