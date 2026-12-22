export { CODEGEN_PROMPT } from './prompts'

export { getComponentCatalog, registerComponentCatalog } from './component-catalog'
export type {
  ComponentCatalog,
  ComponentCatalogInsertInput,
  ComponentCatalogLibraryAsset
} from './component-catalog'
export { ALL_TOOLS, CORE_TOOLS, EXTENDED_TOOLS } from './registry'
export { exportImage } from './vector'
export {
  defineTool,
  nodeToResult,
  nodeSummary,
  requireNode,
  NodeNotFoundError,
  toolChangesDocument,
  toolDeadline,
  SLOW_TOOL_DEADLINE_MS,
  toolFailure
} from './schema'
export type { ToolDef, ToolExecution, ToolCapability } from './schema'
export {
  isAtomicTool,
  isToolExposed,
  isToolForDocuments,
  toolInputFor,
  parseToolArgs,
  type ToolInterface,
  type ToolExposure
} from './schema'
export {
  jsonSchemaTarget,
  toolJSONSchema,
  toolNumber,
  toolNumberSchema,
  toolStandardJSONSchema
} from './schema'
export type { JSONSchemaTarget } from './schema'
export { toolsToAI, buildDebugLog } from './ai-adapter'
export type {
  ToolLogEntry,
  ToolDebugLog,
  AIAdapterOptions,
  ModelImage,
  StepBudget
} from './ai-adapter'
export {
  calcClusterConfidence,
  compileScript,
  diffDocuments,
  diffPageLayersJSX,
  wrapEvalCode
} from './analyze'
export type {
  AnalyzeClustersResult,
  AnalyzeColorsResult,
  AnalyzeOverlapsResult,
  AnalyzeSpacingResult,
  AnalyzeTypographyResult,
  DocumentDiff,
  DocumentDiffOptions,
  LayerCluster,
  LayerJSXChange,
  SimilarColorCluster,
  SpacingValue,
  TypographyStyle
} from './analyze'
export type { DesignTokensResult, ExportCodeResult, ExportedCodeFile } from './codegen'
export type { AutomationDocumentSummary } from './documents'
export type { ListedVariable, ListVariablesResult } from './variables'
export type {
  DocumentInfoResult,
  DocumentPageInfo,
  FindNodesResult,
  GetNodeResult,
  ListPagesResult,
  PageTreeResult,
  QueryNodesResult,
  TreeEntry
} from './read'
export {
  VALID_OVERLAP_CATEGORIES,
  VALID_OVERLAP_SCOPES,
  VALID_OVERLAP_SEVERITIES,
  parseOverlapCategories,
  parseOverlapScope,
  parseOverlapSeverity
} from './analyze/overlaps/params'
export {
  photoPlacementOutputSchema,
  photoSearchOutputSchema,
  type PhotoPlacementOutput,
  type PhotoSearchOutput,
  type StockPhoto
} from './stock-photo'
export {
  importMermaid,
  importSVG,
  importWebPage,
  setWebPageImporter,
  type WebPageImporter,
  type WebPageImportRequest
} from './create'
export { arrangeNodes } from './structure'
