/** Figma's motion presets, by the names their definitions end with. */
export const MOTION_PRESET_KINDS = [
  'position',
  'scale',
  'rotation',
  'size',
  'opacity',
  'path',
  'text_stagger'
] as const
export type MotionPresetKind = (typeof MOTION_PRESET_KINDS)[number]
