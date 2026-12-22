import type { layerCode as LayerCode } from './code/index'
import type { renderNodesToPPTX as RenderNodesToPPTX } from './formats/pptx'
export { IORegistry } from './registry'
export { extractExportGraph, findPageId } from './subgraph'
export {
  BUILTIN_IO_FORMATS,
  type BuiltinIOFormatId,
  DOCUMENT_EXTENSIONS,
  documentKindOfFile,
  figFormat,
  penFormat,
  sketchFormat,
  pngFormat,
  jpgFormat,
  webpFormat,
  svgFormat,
  jsxFormat,
  htmlFormat,
  tailwindJSXFormat
} from './formats'
export { vectorElement } from './formats/html/vectors'
export {
  CODE_FRAMEWORKS,
  type CodeFile,
  type CodeFramework,
  type LayerCodeOptions
} from './code/meta'
/** Loads the code generators only when a layer is turned into code. */
export const layerCode: typeof LayerCode = async (...args) => {
  const { layerCode: run } = await import('./code/index')
  return run(...args)
}
export type { PPTXExportOptions, PPTXExportStats, PPTXRasterize } from './formats/pptx'
/** Loads the PPTX writer only when a deck is exported as PowerPoint. */
export const renderNodesToPPTX: typeof RenderNodesToPPTX = async (...args) => {
  const { renderNodesToPPTX: run } = await import('./formats/pptx')
  return run(...args)
}
export type {
  IOFormatRole,
  IOFormatCategory,
  IOTextEncoding,
  IOBinaryData,
  IOTextData,
  IOData,
  ReadDocumentInput,
  ReadDocumentResult,
  ExportTarget,
  ExportRequest,
  ExportAsset,
  ExportResult,
  ExportFeatureWarning,
  ExportWarning,
  HTMLExportOptions,
  IOContext,
  FigWriteOptions,
  RasterExportOptions,
  SVGExportOptions,
  IOFormatSupport,
  IOFormatExportOptions,
  IOFormatAdapter
} from './types'
