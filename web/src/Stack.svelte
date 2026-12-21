<script lang="ts">
  import { Mark3D } from './lib/ui'

  let width = $state(0)
</script>

<!-- The mark, standing on its datum line. It keeps the footprint of the drawing it replaced. -->
<div class="art" bind:clientWidth={width}>
  {#if width}<Mark3D size={Math.round(width * .56)} datum/>{/if}
</div>

<style>
  .art { display: grid; place-items: center; width: 100%; aspect-ratio: 360 / 202 }
</style>
