import { expect, test } from 'bun:test'

import { readFigCrateManifest } from '#fig/crate/index'
import { createArchiveDocumentReader } from '#fig/document/read'

import { runsHeavyTests } from '@open-pencil/test-support/heavy'
import { readFixtureBytes } from '@open-pencil/test-support/paths'

for (const fixture of ['material3.fig', 'nuxtui.fig']) {
  test.if(runsHeavyTests)(
    `the Rust crate reads the page manifest of ${fixture} as the TypeScript reader lists it`,
    async () => {
      const bytes = readFixtureBytes(fixture)
      const opened = createArchiveDocumentReader(new Uint8Array(bytes).buffer, new Set())
      const expected = opened.reader.pages.map((page) => ({
        sourceId: page.id,
        name: page.name,
        position: page.position,
        internalOnly: page.internalOnly
      }))
      expect(await readFigCrateManifest(bytes)).toEqual(expected)
    },
    600_000
  )
}
