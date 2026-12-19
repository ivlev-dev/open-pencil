import type { OutlineCommand } from './harfbuzz'

const VERB: Readonly<Record<string, number>> = { Z: 0, M: 1, L: 2, C: 4 }
const FLOATS: Readonly<Record<string, number>> = { Z: 0, M: 2, L: 2, Q: 6, C: 6 }

/**
 * Writes outline commands as a `.fig` geometry commands blob: one verb byte per command, then its
 * floats as little-endian float32, y flipped and coordinates divided by `scale`. Quadratic curves
 * become cubics. The same format the Fig package's encoder writes, kept local so path text edits
 * do not load that package's runtime.
 */
export function encodePathCommandsBlob(commands: readonly OutlineCommand[], scale = 1): Uint8Array {
  const byteCount = commands.reduce(
    (total, command) => total + 1 + 4 * (FLOATS[command.type] ?? 0),
    0
  )
  const blob = new Uint8Array(byteCount)
  const view = new DataView(blob.buffer)
  let cursor = 0
  let originX = 0
  let originY = 0

  const number = (value = 0) => {
    view.setFloat32(cursor, value / scale, true)
    cursor += 4
  }
  const coordinate = (x = 0, y = 0) => {
    number(x)
    number(-y)
  }

  for (const command of commands) {
    if (command.type === 'Z') {
      blob[cursor++] = VERB.Z
      continue
    }
    if (command.type === 'Q') {
      const controlX = command.x1 ?? 0
      const controlY = command.y1 ?? 0
      const endX = command.x ?? 0
      const endY = command.y ?? 0
      const cubic: Array<[number, number]> = [
        [originX + (2 / 3) * (controlX - originX), originY + (2 / 3) * (controlY - originY)],
        [endX + (2 / 3) * (controlX - endX), endY + (2 / 3) * (controlY - endY)],
        [endX, endY]
      ]
      blob[cursor++] = VERB.C
      for (const [x, y] of cubic) coordinate(x, y)
      originX = endX
      originY = endY
      continue
    }
    blob[cursor++] = VERB[command.type] ?? 0
    if (command.type === 'C') coordinate(command.x1, command.y1)
    if (command.type === 'C') coordinate(command.x2, command.y2)
    coordinate(command.x, command.y)
    originX = command.x ?? 0
    originY = command.y ?? 0
  }
  return blob
}
