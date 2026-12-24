<script lang="ts">
  import ListChecks from '@lucide/svelte/icons/list-checks'
  import Zap from '@lucide/svelte/icons/zap'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import Lightbulb from '@lucide/svelte/icons/lightbulb'
  import GitBranchPlus from '@lucide/svelte/icons/git-branch-plus'
  import Layers from '@lucide/svelte/icons/layers'
  import Search from '@lucide/svelte/icons/search'
  import Server from '@lucide/svelte/icons/server'
  import Blocks from '@lucide/svelte/icons/blocks'
  import FileText from '@lucide/svelte/icons/file-text'
  import Wrench from '@lucide/svelte/icons/wrench'
  import type { Role } from './api'
  import { models } from './models.svelte'
  import { starterCards, type StarterKey } from './starters'
  import { ChoiceCards } from './lib/ui'

  let { role, admin, chosen, choose, disabled = false }: {
    role: Role; admin: boolean; chosen?: StarterKey; choose: (key: StarterKey) => void; disabled?: boolean
  } = $props()
  const icons = {
    'mini-sprint': ListChecks, 'quick-fix': Zap, question: MessageCircleQuestionMark,
    'explore-idea': Lightbulb, 'follow-up-spec': GitBranchPlus, 'big-feature': Layers,
    'investigate-problem': Search,
    'add-machine': Server, 'set-up-project': Blocks, 'admin-work': Wrench, 'read-instructions': FileText,
  }
  let choices = $derived(starterCards(role, admin).map(card => ({
    value: card.key, label: card.label, line: card.line, icon: icons[card.key],
    title: models.resolve(role, { workload: card.workload }).label,
  })))
</script>

<ChoiceCards label="Start with" {choices} value={chosen} {choose} {disabled}/>
