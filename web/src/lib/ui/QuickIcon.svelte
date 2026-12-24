<script lang="ts">
  import './quickIcons.css'
  import { quickIcons, type QuickIconName } from './quickIcons'

  // The picture of a quick start: 44 on its card, 30 on its dialog, 16 to 20 beside a chat's name.
  // Put `qi-host` on the control around it for its motion.
  let { name, size = 44 }: { name: QuickIconName; size?: number } = $props()
</script>

<svg class={['qi', 'i-' + name, size <= 20 ? 'qi--sm' : size <= 30 && 'qi--md']} width={size} height={size}
  viewBox="0 0 32 32" aria-hidden="true">{@html quickIcons[name]}</svg>
