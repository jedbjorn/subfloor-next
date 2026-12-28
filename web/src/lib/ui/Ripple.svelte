<script lang="ts">
  // The glow behind an agent's icon: a 48 px fade from the left of its card, in the colour of
  // what the agent is doing. `live` sends one soft wave through it every 2.6 s; without it the
  // glow holds still. Every ripple on the page keeps one clock, so a list moves together.
  // Put it first in a positioned card and lift the card's own content over it.
  let { tone, live = false }: { tone: 'sky' | 'sea' | 'amber' | 'grey'; live?: boolean } = $props()
  let clock = $derived(live ? (-((performance.now() / 1000) % 2.6)).toFixed(3) + 's' : '0s')
</script>

<i class={['sf-ripple', tone, { live }]} style:--sf-ripple-clock={clock} aria-hidden="true"></i>

<style>
  i { position: absolute; left: 4px; top: 3px; width: 48px; height: 32px; overflow: hidden; border-radius: 4px; pointer-events: none }
  .sky { --c: var(--ripple-sky) }
  .sea { --c: var(--ripple-sea) }
  .amber { --c: var(--ripple-amber) }
  .grey { --c: var(--ripple-grey) }
  i::before, .live::after { content: ''; position: absolute; inset: 0 }
  i::before { background: linear-gradient(90deg, var(--c), color-mix(in srgb, var(--c) 10%, transparent) 24px, transparent 48px) }
  .live::before { animation: sf-ripple-glow 2.6s ease-in-out var(--sf-ripple-clock, 0s) infinite }
  .live::after {
    background: radial-gradient(circle at -5px 50%, transparent 40%, color-mix(in srgb, var(--c) 20%, transparent) 53%,
      color-mix(in srgb, var(--c) 62%, transparent) 66%, transparent 83%);
    animation: sf-ripple-wave 2.6s linear var(--sf-ripple-clock, 0s) infinite;
  }
  @keyframes sf-ripple-glow {
    0%, 100% { opacity: .68 }
    42% { opacity: 1 }
    78% { opacity: .68 }
  }
  @keyframes sf-ripple-wave {
    0%, 21% { transform: translateX(-35px); opacity: 0 }
    38% { opacity: .9 }
    54% { opacity: .55 }
    74%, 100% { transform: translateX(9px); opacity: 0 }
  }
  /* Reduced motion: the still glow, no wave. */
  @media (prefers-reduced-motion: reduce) {
    .live::before, .live::after { animation: none !important }
    .live::after { display: none }
  }
</style>
