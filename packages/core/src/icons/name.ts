/** `prefix:name` split, or null when the name has no set. */
export function parseIconName(name: string): { prefix: string; iconName: string } | null {
  const colon = name.indexOf(':')
  if (colon <= 0 || colon === name.length - 1) return null
  return { prefix: name.slice(0, colon), iconName: name.slice(colon + 1) }
}
