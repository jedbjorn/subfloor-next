// The quick-start icons, drawn on the mark's 32 unit square. A plate is the mark's rhombus, twice as wide as it is
// high; a band is the edge of the plate under it, as in the mark. Blue plates are what is there. Ink is what is done
// to them. Sunset is the point: one piece in each, the part the task is about. A new task's icon joins this family.
const n2 = (n: number) => +n.toFixed(2)
const rh = (cx: number, cy: number, w: number) => `M${n2(cx - w)} ${n2(cy)}L${n2(cx)} ${n2(cy - w / 2)}L${n2(cx + w)} ${n2(cy)}L${n2(cx)} ${n2(cy + w / 2)}Z`
const band = (cx: number, cy: number, w: number, d: number) => `M${n2(cx - w)} ${n2(cy)}L${n2(cx - w + d)} ${n2(cy - d / 2)}L${n2(cx)} ${n2(cy + w / 2 - d)}L${n2(cx + w - d)} ${n2(cy - d / 2)}L${n2(cx + w)} ${n2(cy)}L${n2(cx)} ${n2(cy + w / 2)}Z`
const base = `<path class="b2" d="${band(16, 25, 12, 3.8)}"/><path class="b1" d="${rh(16, 20.5, 12)}"/>`
export const quickIcons = {
  // the next floor, still a dashed outline, and the pencil that draws it
  'start-spec': `<path class="b2" d="${band(14, 20.5, 12, 4)}"/><path class="dash" d="${rh(14, 14, 12)}"/>
    <g transform="translate(20.6 11.3) rotate(-45)"><g class="pencil-in"><path class="paper" d="M0 0L3.8-2.2H12.4a1 1 0 0 1 1 1V1.2a1 1 0 0 1-1 1H3.8Z"/><path d="M10.3-2.2V2.2"/><path class="b3 edge" d="M-.6 0L3.8-2.2V2.2Z"/></g></g>`,
  // one small plate, off the ground and in a hurry
  'mini-sprint': `<ellipse class="shade" cx="20" cy="27.4" rx="6.4" ry="1.5"/>
    <g class="hop"><path class="b1" d="${rh(20, 13.5, 8.5)}"/><path class="b3" d="${band(20, 17.75, 8.5, 3.4)}"/></g>
    <path class="lines" d="M3.5 12.5h4.5M2 17h5.5M5 21.5h3.5"/>`,
  // a broom over the plates
  'decisions-maintenance': `${base}
    <g transform="translate(18.6 9.6) rotate(33)"><g class="broom"><path d="M0-9V0"/><path class="b3 edge" d="M-2.200 0H2.200L4.400 8.400H-4.400Z"/><path class="dark-line" d="M-1.300 4.200L-1.900 8M1.300 4.200L1.900 8"/></g></g>
    <path class="lines" d="M3.500 11.500h3.500M2 15.500h3"/>`,
  // the whole stack, running: the mark itself with speed lines
  'start-sprint': `<g class="run"><path class="b1" d="${rh(20, 9.5, 10.5)}"/><path class="b2" d="${band(20, 14.75, 10.5, 3.6)}"/><path class="b3" d="${band(20, 20, 10.5, 3.6)}"/></g>
    <path class="lines" d="M3 9.5h4M1.5 15h5.500M3.500 20.500h3.500"/>`,
  // a plate that has slipped out of line, and the ladybird sitting on it
  'ui-fix': `<path class="b2" d="${band(15, 23, 12, 4)}"/>
    <g transform="translate(3.4 -1.7)"><g class="tile-in"><path class="b1" d="${rh(15, 17, 12)}"/></g></g>
    <g transform="translate(2.4 .6)"><g class="lady-in">
      <g class="feelers"><path d="M13.4 5.2L11.800 2.800M18.600 5.200l1.600-2.400"/></g>
      <path d="M10.9 9L8.7 8.2M10.7 12l-2.2.9M21.1 9l2.200-.800M21.300 12l2.200.900"/>
      <circle class="b3 edge" cx="16" cy="10.3" r="5.2"/>
      <path class="dark" d="M12.2 6.9a5.2 5.2 0 0 1 7.6 0a5.400 2.400 0 0 1-7.600 0Z"/>
      <path class="dark-line" d="M16 8.200v7"/>
      <circle class="dark" cx="13.4" cy="11.6" r="1.1"/><circle class="dark" cx="18.6" cy="11.6" r="1.1"/>
    </g></g>`,
  // two plates, and what gets out underneath
  'data-leak-audit': `<path class="b1" d="${rh(16, 7, 12.5)}"/><path class="b2" d="${band(16, 12.75, 12.5, 3.8)}"/>
    <path class="b3 bead" d="M16 18.600c-.900 1.100-1.500 1.900-1.500 2.700a1.500 1.500 0 0 0 3 0c0-.800-.600-1.600-1.500-2.700Z"/>
    <path class="b3 drop" d="M16 22.400c-1.900 2.400-3.100 3.900-3.100 5.400a3.100 3.100 0 0 0 6.200 0c0-1.500-1.200-3-3.100-5.400Z"/>`,
  // a memory module whose use climbs, bar by bar, until the last one goes through the top
  'ram-audit': `<path class="b2" d="M4 10h24a1.300 1.300 0 0 1 1.300 1.300v9.700H2.700v-9.700A1.300 1.300 0 0 1 4 10Z"/>
    <path d="M5.500 23.200v2.600M9 23.200v2.600M12.500 23.200v2.600M19.500 23.200v2.600M23 23.200v2.600M26.500 23.200v2.600"/>
    <rect class="b1 bar" x="5.200" y="15.600" width="3.600" height="2.800"/><rect class="b1 bar" x="11.200" y="13.800" width="3.600" height="4.600"/><rect class="b1 bar" x="17.200" y="12.200" width="3.600" height="6.200"/>
    <rect class="b3 bar over" x="23.200" y="5" width="3.600" height="13.400"/>
    <path class="hot pop" d="M21.800 3.200l-1.200-1.200M28.200 3.200l1.200-1.200"/>`,
  // checks above the plates, with a duplicate that drops out
  'test-audit': `${base}
    <path class="fat" d="M7 6l3 3 6-6M7 13l3 3 6-6"/>
    <path class="hot fat duplicate" d="M16 13l3 3 6-6"/>`,
  // three flags gathered on one plate
  'flag-sweep': `${base}
    <g class="fl l"><path d="M11 21L9.600 8.600"/><path class="b3 edge" d="M9.500 8.200l5.300 1.500-4.900 2.700Z"/></g>
    <g class="fl r"><path d="M21 21l1.400-12.400"/><path class="b3 edge" d="M22.500 8.200l5.200 2.600-5.700 1.600Z"/></g>
    <g class="fl m"><path d="M16 22.500V4.600"/><path class="b3 edge" d="M16 4.200l6.200 2.500-6.200 2.500Z"/></g>`,
  // a small machine arriving on the plate, and the plus that adds it
  'add-machine': `${base}
    <g class="box"><rect class="paper" x="6.500" y="7" width="14.500" height="12" rx="2.200"/><path d="M10.600 14.800q3.100 1.700 6.200 0"/><circle class="inkfill" cx="10.800" cy="11.300" r="1.150"/><circle class="inkfill" cx="16.600" cy="11.300" r="1.150"/></g>
    <path class="hot plus" d="M26 4.500v6M23 7.500h6"/>`,
  // a cog above the plates, its hub lit
  'set-up-project': `${base}
    <g class="cog"><path d="M16 3.200v2.200M16 16.600v2.200M8.200 11h2.200M21.600 11h2.200M10.500 5.500l1.550 1.550M19.950 14.950l1.550 1.550M21.500 5.500l-1.550 1.550M12.050 14.950L10.500 16.500"/>
    <circle class="paper" cx="16" cy="11" r="5"/><circle class="b3" cx="16" cy="11" r="1.900"/></g>`,
  // a spanner on a bolt, above the plates
  'admin-work': `${base}
    <g transform="translate(10.8 15.6) rotate(-45)"><g class="span"><path class="fat" d="M4.6 0H10.6"/><path d="M-2.9-2.9A4.1 4.1 0 1 1-2.9 2.9"/><path d="M17.2-2.4A3.4 3.4 0 1 0 17.2 2.4"/></g><circle class="b3" cx="0" cy="0" r="2"/></g>`,
  // a written sheet above the plates, and the one line of it that still holds
  'read-instructions': `${base}
    <g class="box"><path class="paper" d="M9.500 2.500H18.500L23 7V18.200a1.300 1.300 0 0 1-1.300 1.300H9.500a1.300 1.300 0 0 1-1.300-1.300V3.800A1.300 1.300 0 0 1 9.500 2.500Z"/><path d="M11.800 7.500h4.200M11.800 15.500h5.500"/><path class="hot" d="M11.800 11.500h7.600"/></g>`,
} satisfies Record<string, string>

export type QuickIconName = keyof typeof quickIcons
