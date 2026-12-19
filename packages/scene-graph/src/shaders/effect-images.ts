import type { Effect } from '../types'

/** The images Shader effects draw through, by their frame hashes. */
export function shaderEffectImages(effects: readonly Effect[]): string[] {
  return effects.flatMap((effect) =>
    effect.type === 'SHADER' && effect.shader ? [effect.shader.image] : []
  )
}
