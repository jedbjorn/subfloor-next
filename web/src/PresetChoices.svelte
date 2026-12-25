<script lang="ts">
  import Layers from '@lucide/svelte/icons/layers'
  import Blocks from '@lucide/svelte/icons/blocks'
  import Zap from '@lucide/svelte/icons/zap'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import { workloads, type Workload } from './models.svelte'
  import { ChoiceCards } from './lib/ui'

  // `focus`: in a dialog, focus starts on the chosen one.
  let { selected, choose, focus = false }: { selected?: Workload; choose: (workload: Workload) => void; focus?: boolean } = $props()
  const icons = { big: Layers, medium: Blocks, quick: Zap, question: MessageCircleQuestionMark }
  const lines = {
    big: 'Complex, multi-step work',
    medium: 'A feature or improvement',
    quick: 'A small, focused change',
    question: 'Research or explanation',
  }
  const choices = (Object.keys(workloads) as Workload[]).map(key => ({
    value: key, label: workloads[key], line: lines[key], icon: icons[key],
  }))
</script>

<ChoiceCards label="Model presets" {choices} value={selected} {focus} {choose}/>
