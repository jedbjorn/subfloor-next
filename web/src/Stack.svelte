<script lang="ts"></script>
<!-- The floor mark expanded into an isometric projection. -->
<svg viewBox="0 0 360 202" aria-hidden="true" fill="none" stroke-linejoin="round">
  <defs>
    <pattern id="grid" width="36" height="18" patternUnits="userSpaceOnUse">
      <path d="M0 0l36 18m0-18L0 18" stroke="#719ed2" opacity=".18" stroke-width=".7"/>
    </pattern>
    <radialGradient id="fade">
      <stop offset=".35" stop-color="white"/><stop offset="1" stop-color="white" stop-opacity="0"/>
    </radialGradient>
    <mask id="cut"><ellipse cx="180" cy="106" rx="180" ry="97" fill="url(#fade)"/></mask>
    <linearGradient id="glass" x2="1" y2="1">
      <stop stop-color="#294d80"/><stop offset=".7" stop-color="#3267ac"/><stop offset="1" stop-color="#78b8ff"/>
    </linearGradient>
  </defs>
  <g mask="url(#cut)"><path fill="url(#grid)" d="M0 0h360v202H0z"/></g>
  <g stroke="#609cec" stroke-width=".9">
    <path d="M72 90l72 36m144-36-72 36M90 153l54-27m126 27-54-27"/>
    <path d="M108 126l72-36 72 36v8l-72 36-72-36z" fill="#162745"/>
    <path d="M108 126l72-36 72 36-72 36z" fill="#1e3963"/>
    <path d="M108 99l72-36 72 36v8l-72 36-72-36z" fill="#234476"/>
    <path d="M108 99l72-36 72 36-72 36z" fill="#28518b"/>
    <path d="M108 72l72-36 72 36v8l-72 36-72-36z" fill="#3160a3" stroke="#91beff"/>
    <path d="M108 72l72-36 72 36-72 36z" fill="url(#glass)" stroke="#a8d1ff"/>
    <path d="M108 72l72-36 72 36-72 36z" fill="url(#grid)" stroke="none"/>
    <path d="M180 108v8m0 19v8m0 19v8" stroke="#97c9ff"/>
    <path d="M108 82v16m0 11v16m144-43v16m0 11v16" stroke-dasharray="2 3"/>
    <path d="M72 90V54l36 18m144 0 36-18v36" opacity=".6" stroke-dasharray="3 4"/>
    <g fill="#9dcaff">
      <circle cx="72" cy="90" r="2"/><circle cx="288" cy="90" r="2"/>
      <circle cx="90" cy="153" r="2"/><circle cx="270" cy="153" r="2"/>
    </g>
  </g>
  <path d="M169 60l3 14-26-1m35 9 23-11" stroke="white" stroke-width="4" stroke-linecap="round"/>
</svg>

<style>
  svg { display: block; width: 100% }
</style>
