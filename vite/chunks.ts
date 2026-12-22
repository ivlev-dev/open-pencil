/**
 * Foundational packages imported by nearly every panel and dialog. Without grouping they are
 * split into one tiny chunk per helper module whenever a new lazy feature imports them; a few
 * package chunks keep the entry graph from turning into hundreds of requests.
 */
export function sharedChunks(moduleId: string): string | null {
  if (moduleId.includes('/es-toolkit/') || moduleId.includes('/packages/std/')) {
    return 'vendor-std'
  }
  // XPath is imported by the canvas menu directly; keep it out of the tools registry chunk so
  // the registry and its code-generation dependencies stay behind lazy tool loading.
  if (moduleId.includes('/packages/core/src/xpath')) return 'core-xpath'
  if (moduleId.includes('/packages/theme/')) return 'vendor-theme'
  if (moduleId.includes('/packages/scene-graph/')) return 'vendor-scene-graph'
  if (moduleId.includes('/reka-ui/')) return 'vendor-reka'
  return null
}
