import { defineConfig } from 'tsdown'
import raw from 'unplugin-raw/rolldown'

import { libraryConfig } from '@open-pencil/package-artifacts-tools/tsdown'

export default defineConfig(
  libraryConfig({
    entry: {
      index: './src/index.ts',
      spec: './src/spec.ts',
      'jsx-runtime': './src/jsx-runtime.ts',
      'jsx-dev-runtime': './src/jsx-dev-runtime.ts'
    },
    // Each module in a file of its own, so the spec entry's light imports never share a chunk
    // with the exporter that loads `@open-pencil/emit` on demand.
    chunks: 'unbundle',
    // `reference/index.ts` imports the authoring guide as text.
    plugins: [raw()]
  })
)
