export type Chord = { key: number; mods: number }
export type KeySettings = {
  keys: Chord[]
  defaults: Chord[]
  invalid_keys: boolean
  conflicts: string[]
  no_hotkeys: boolean
  macos: boolean
}
export const actions = ['K', 'E', 'D', 'V']
export const keyName = (code: number) => code >= 112 ? 'F' + (code - 111) : String.fromCharCode(code)
export function parts(chord: Chord, mac: boolean) {
  if (!chord) return []
  const mods = mac ? ['⌃', '⌥', '⇧', '⌘'] : ['Ctrl', 'Alt', 'Shift', 'Win']
  return [...mods.filter((_, i) => chord.mods & (1 << i)), keyName(chord.key)]
}
export function fromEvent(event: KeyboardEvent): Chord | null {
  const { code, ctrlKey, altKey, shiftKey, metaKey } = event
  const key = /^(Key[A-Z]|Digit[0-9])$/.test(code) ? code.charCodeAt(code.length - 1)
    : /^F([1-9]|1[0-2])$/.test(code) ? Number(code.slice(1)) + 111 : 0
  const mods = +ctrlKey | (+altKey << 1) | (+shiftKey << 2) | (+metaKey << 3)
  return key ? { key, mods } : null
}
