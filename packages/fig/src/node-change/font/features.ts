import type { NodeChange } from '@open-pencil/kiwi/fig/codec'
import type { FontFeature } from '@open-pencil/scene-graph'

/**
 * Tags Figma's `OpenTypeFeature` schema can encode. `toggledOn/OffOTFeatures` are typed as
 * `OpenTypeFeature[]`, so only these belong there; everything else has to map to a typed text
 * field, or the encoder rejects the tag and the whole `.fig` export fails. Listed statically so
 * import never has to parse the bundled schema (`packages/kiwi/src/fig/schema/fig.kiwi`).
 */
const OT_FEATURE_TAGS: ReadonlySet<string> = new Set([
  'PCAP',
  'C2PC',
  'CASE',
  'CPSP',
  'TITL',
  'UNIC',
  'ZERO',
  'SINF',
  'ORDN',
  'AFRC',
  'DNOM',
  'NUMR',
  'LIGA',
  'CLIG',
  'DLIG',
  'HLIG',
  'RLIG',
  'AALT',
  'CALT',
  'RCLT',
  'SALT',
  'RVRN',
  'VERT',
  'SWSH',
  'CSWH',
  'NALT',
  'CCMP',
  'STCH',
  'HIST',
  'SIZE',
  'ORNM',
  'ITAL',
  'RAND',
  'DTLS',
  'FLAC',
  'MGRK',
  'SSTY',
  'KERN',
  'FWID',
  'HWID',
  'HALT',
  'TWID',
  'QWID',
  'PWID',
  'JUST',
  'LFBD',
  'OPBD',
  'RTBD',
  'PALT',
  'PKNA',
  'LTRA',
  'LTRM',
  'RTLA',
  'RTLM',
  'ABRV',
  'ABVM',
  'ABVS',
  'VALT',
  'VHAL',
  'BLWF',
  'BLWM',
  'BLWS',
  'AKHN',
  'CJCT',
  'CFAR',
  'CPCT',
  'CURS',
  'DIST',
  'EXPT',
  'FALT',
  'FINA',
  'FIN2',
  'FIN3',
  'HALF',
  'HALN',
  'HKNA',
  'HNGL',
  'HOJO',
  'INIT',
  'ISOL',
  'JP78',
  'JP83',
  'JP90',
  'JP04',
  'LJMO',
  'LOCL',
  'MARK',
  'MEDI',
  'MED2',
  'MKMK',
  'NLCK',
  'NUKT',
  'PREF',
  'PRES',
  'VPAL',
  'PSTF',
  'PSTS',
  'RKRF',
  'RPHF',
  'RUBY',
  'SMPL',
  'TJMO',
  'TNAM',
  'TRAD',
  'VATU',
  'VJMO',
  'VKNA',
  'VKRN',
  'VRTR',
  'VRT2',
  'SS01',
  'SS02',
  'SS03',
  'SS04',
  'SS05',
  'SS06',
  'SS07',
  'SS08',
  'SS09',
  'SS10',
  'SS11',
  'SS12',
  'SS13',
  'SS14',
  'SS15',
  'SS16',
  'SS17',
  'SS18',
  'SS19',
  'SS20',
  'CV01',
  'CV02',
  'CV03',
  'CV04',
  'CV05',
  'CV06',
  'CV07',
  'CV08',
  'CV09',
  'CV10',
  'CV11',
  'CV12',
  'CV13',
  'CV14',
  'CV15',
  'CV16',
  'CV17',
  'CV18',
  'CV19',
  'CV20',
  'CV21',
  'CV22',
  'CV23',
  'CV24',
  'CV25',
  'CV26',
  'CV27',
  'CV28',
  'CV29',
  'CV30',
  'CV31',
  'CV32',
  'CV33',
  'CV34',
  'CV35',
  'CV36',
  'CV37',
  'CV38',
  'CV39',
  'CV40',
  'CV41',
  'CV42',
  'CV43',
  'CV44',
  'CV45',
  'CV46',
  'CV47',
  'CV48',
  'CV49',
  'CV50',
  'CV51',
  'CV52',
  'CV53',
  'CV54',
  'CV55',
  'CV56',
  'CV57',
  'CV58',
  'CV59',
  'CV60',
  'CV61',
  'CV62',
  'CV63',
  'CV64',
  'CV65',
  'CV66',
  'CV67',
  'CV68',
  'CV69',
  'CV70',
  'CV71',
  'CV72',
  'CV73',
  'CV74',
  'CV75',
  'CV76',
  'CV77',
  'CV78',
  'CV79',
  'CV80',
  'CV81',
  'CV82',
  'CV83',
  'CV84',
  'CV85',
  'CV86',
  'CV87',
  'CV88',
  'CV89',
  'CV90',
  'CV91',
  'CV92',
  'CV93',
  'CV94',
  'CV95',
  'CV96',
  'CV97',
  'CV98',
  'CV99'
])

const BOOLEAN_FEATURES = [
  ['fontVariantCommonLigatures', 'LIGA'],
  ['fontVariantContextualLigatures', 'CALT'],
  ['fontVariantDiscretionaryLigatures', 'DLIG'],
  ['fontVariantHistoricalLigatures', 'HLIG'],
  ['fontVariantOrdinal', 'ORDN'],
  ['fontVariantSlashedZero', 'ZERO']
] as const

const ENUM_FEATURES = [
  ['fontVariantNumericFigure', { LINING: 'LNUM', OLDSTYLE: 'ONUM' }],
  ['fontVariantNumericSpacing', { PROPORTIONAL: 'PNUM', TABULAR: 'TNUM' }],
  ['fontVariantNumericFraction', { DIAGONAL: 'FRAC', STACKED: 'AFRC' }],
  [
    'fontVariantCaps',
    {
      SMALL: 'SMCP',
      PETITE: 'PCAP',
      ALL_SMALL: ['SMCP', 'C2SC'],
      ALL_PETITE: ['PCAP', 'C2PC'],
      UNICASE: 'UNIC',
      TITLING: 'TITL'
    }
  ]
] as const

const BOOLEAN_FEATURE_EXPORT = Object.fromEntries(
  BOOLEAN_FEATURES.map(([field, tag]) => [tag, field])
) as Partial<Record<string, (typeof BOOLEAN_FEATURES)[number][0]>>

const ENUM_FEATURE_EXPORT: Partial<
  Record<string, { field: (typeof ENUM_FEATURES)[number][0]; value: string }>
> = {
  LNUM: { field: 'fontVariantNumericFigure', value: 'LINING' },
  ONUM: { field: 'fontVariantNumericFigure', value: 'OLDSTYLE' },
  PNUM: { field: 'fontVariantNumericSpacing', value: 'PROPORTIONAL' },
  TNUM: { field: 'fontVariantNumericSpacing', value: 'TABULAR' },
  FRAC: { field: 'fontVariantNumericFraction', value: 'DIAGONAL' },
  AFRC: { field: 'fontVariantNumericFraction', value: 'STACKED' },
  SMCP: { field: 'fontVariantCaps', value: 'SMALL' },
  PCAP: { field: 'fontVariantCaps', value: 'PETITE' },
  C2SC: { field: 'fontVariantCaps', value: 'ALL_SMALL' },
  C2PC: { field: 'fontVariantCaps', value: 'ALL_PETITE' },
  UNIC: { field: 'fontVariantCaps', value: 'UNICASE' },
  TITL: { field: 'fontVariantCaps', value: 'TITLING' }
}

function addFeature(
  features: FontFeature[] | undefined,
  tag: string,
  enabled: boolean
): FontFeature[] {
  const normalizedTag = tag.toUpperCase()
  if (features === undefined) return [{ tag: normalizedTag, enabled }]
  for (const feature of features) if (feature.tag === normalizedTag) return features
  features.push({ tag: normalizedTag, enabled })
  return features
}

const EMPTY_FEATURES: FontFeature[] = []

// eslint-disable-next-line complexity -- one text's font features read from its record fields
export function convertFontFeatures(nc: NodeChange): FontFeature[] {
  let features: FontFeature[] | undefined
  const common = nc.fontVariantCommonLigatures
  if (common !== undefined) features = addFeature(features, 'LIGA', common)
  const contextual = nc.fontVariantContextualLigatures
  if (contextual !== undefined) features = addFeature(features, 'CALT', contextual)
  const discretionary = nc.fontVariantDiscretionaryLigatures
  if (discretionary !== undefined) features = addFeature(features, 'DLIG', discretionary)
  const historical = nc.fontVariantHistoricalLigatures
  if (historical !== undefined) features = addFeature(features, 'HLIG', historical)
  const ordinal = nc.fontVariantOrdinal
  if (ordinal !== undefined) features = addFeature(features, 'ORDN', ordinal)
  const slashedZero = nc.fontVariantSlashedZero
  if (slashedZero !== undefined) features = addFeature(features, 'ZERO', slashedZero)
  const figure = nc.fontVariantNumericFigure
  if (figure === 'LINING') features = addFeature(features, 'LNUM', true)
  else if (figure === 'OLDSTYLE') features = addFeature(features, 'ONUM', true)
  const spacing = nc.fontVariantNumericSpacing
  if (spacing === 'PROPORTIONAL') features = addFeature(features, 'PNUM', true)
  else if (spacing === 'TABULAR') features = addFeature(features, 'TNUM', true)
  const fraction = nc.fontVariantNumericFraction
  if (fraction === 'DIAGONAL') features = addFeature(features, 'FRAC', true)
  else if (fraction === 'STACKED') features = addFeature(features, 'AFRC', true)
  const caps = nc.fontVariantCaps
  if (caps === 'SMALL') features = addFeature(features, 'SMCP', true)
  else if (caps === 'PETITE') features = addFeature(features, 'PCAP', true)
  else if (caps === 'ALL_SMALL') {
    features = addFeature(features, 'SMCP', true)
    features = addFeature(features, 'C2SC', true)
  } else if (caps === 'ALL_PETITE') {
    features = addFeature(features, 'PCAP', true)
    features = addFeature(features, 'C2PC', true)
  } else if (caps === 'UNICASE') features = addFeature(features, 'UNIC', true)
  else if (caps === 'TITLING') features = addFeature(features, 'TITL', true)
  const toggledOn = nc.toggledOnOTFeatures
  if (toggledOn?.length) for (const tag of toggledOn) features = addFeature(features, tag, true)
  const toggledOff = nc.toggledOffOTFeatures
  if (toggledOff?.length) for (const tag of toggledOff) features = addFeature(features, tag, false)
  return features ?? EMPTY_FEATURES
}

function applyFontFeatureToKiwi(
  nc: NodeChange,
  tag: string,
  enabled: boolean,
  toggledOn: string[],
  toggledOff: string[],
  clearedAxes: Map<string, 'NORMAL'>
): void {
  const booleanField = BOOLEAN_FEATURE_EXPORT[tag]
  if (booleanField) {
    nc[booleanField] = enabled
    return
  }

  const enumField = ENUM_FEATURE_EXPORT[tag]
  if (enumField) {
    // Each axis holds one value, so a disabled toggle clears it to the neutral value rather
    // than inventing the opposite. An enabled tag for the same axis wins over a disabled one,
    // because text such as "TNUM on, PNUM off" describes that one state.
    if (enabled) {
      nc[enumField.field] = enumField.value
      clearedAxes.delete(enumField.field)
    } else if (nc[enumField.field] === undefined) {
      clearedAxes.set(enumField.field, 'NORMAL')
    }
    return
  }

  // A tag the schema cannot express is dropped rather than written as an invalid enum member.
  if (!OT_FEATURE_TAGS.has(tag)) return

  if (enabled) toggledOn.push(tag)
  else toggledOff.push(tag)
}

export function applyFontFeaturesToKiwi(nc: NodeChange, features: FontFeature[]): void {
  const toggledOn: string[] = []
  const toggledOff: string[] = []
  // Applied after the loop so a later enabled tag can cancel a pending clear.
  const clearedAxes = new Map<string, 'NORMAL'>()

  for (const feature of features) {
    applyFontFeatureToKiwi(
      nc,
      feature.tag.toUpperCase(),
      feature.enabled,
      toggledOn,
      toggledOff,
      clearedAxes
    )
  }
  for (const field of clearedAxes.keys()) nc[field] = 'NORMAL'

  if (toggledOn.length > 0) nc.toggledOnOTFeatures = toggledOn
  if (toggledOff.length > 0) nc.toggledOffOTFeatures = toggledOff
}
