// An anchor can move without resizing (for example during a panel slide).
// Track it only while its floating UI is mounted.
export function followLayout(place: () => void) {
  let frame: number
  function move() {
    place()
    frame = requestAnimationFrame(move)
  }
  move()
  return () => cancelAnimationFrame(frame)
}
