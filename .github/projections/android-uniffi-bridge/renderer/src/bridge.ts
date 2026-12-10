import type {Entity} from '@githubnext/projections-sdk/schemas'
import type {SubjectIconName} from '@githubnext/projections-sdk/renderer'

export interface BridgeEntityData {
  domain?: string
  domainTitle?: string
  moduleFile?: string
  owner?: string
  role?: string
  signature?: string
  flat?: boolean
  fields?: Record<string, string>
  variants?: Record<string, string>
}

export interface DomainGroup<T> {
  key: string
  title: string
  items: T[]
}

const DOMAIN_ORDER: readonly string[] = [
  'browser',
  'discovery',
  'memory',
  'blocking',
  'vault',
  'sync',
  'lifecycle',
  'maps',
]

const KIND_ORDER: Record<string, number> = {
  object: 0,
  method: 1,
  function: 2,
  error: 3,
  enum: 4,
  record: 5,
  'core-module': 6,
}

export function bridgeData(entity: Entity): BridgeEntityData {
  return (entity.data ?? {}) as BridgeEntityData
}

export function kindMeta(entity: Entity): {label: string; icon: SubjectIconName} {
  const data = bridgeData(entity)
  switch (entity.kind) {
    case 'object':
      return {label: 'Object', icon: 'host'}
    case 'method':
      return data.role === 'constructor'
        ? {label: 'Constructor', icon: 'plugin'}
        : {label: 'Method', icon: 'symbol'}
    case 'function':
      return {label: 'Function', icon: 'command'}
    case 'record':
      return {label: 'Record', icon: 'schema'}
    case 'enum':
      return {label: 'Enum', icon: 'event'}
    case 'error':
      return {label: 'Error', icon: 'policy'}
    case 'core-module':
      return {label: 'Core module', icon: 'module'}
    default:
      return {label: entity.kind, icon: 'other'}
  }
}

function domainRank(domain: string): number {
  if (domain === 'core') return 10_000
  const idx = DOMAIN_ORDER.indexOf(domain)
  return idx === -1 ? 1_000 : idx
}

function entitySortOrder(a: Entity, b: Entity): number {
  const kindDiff = (KIND_ORDER[a.kind] ?? 99) - (KIND_ORDER[b.kind] ?? 99)
  if (kindDiff !== 0) return kindDiff
  if (a.kind === 'method' && b.kind === 'method') {
    const aCtor = bridgeData(a).role === 'constructor' ? 0 : 1
    const bCtor = bridgeData(b).role === 'constructor' ? 0 : 1
    if (aCtor !== bCtor) return aCtor - bCtor
  }
  return a.label < b.label ? -1 : a.label > b.label ? 1 : 0
}

export function groupByDomain<T>(items: readonly T[], entityOf: (item: T) => Entity): DomainGroup<T>[] {
  const buckets = new Map<string, DomainGroup<T>>()
  for (const item of items) {
    const entity = entityOf(item)
    const data = bridgeData(entity)
    const key = data.domain ?? (entity.kind === 'core-module' ? 'core' : 'other')
    const title =
      data.domainTitle ??
      (entity.kind === 'core-module' ? 'Bridged Canopy Core' : key.charAt(0).toUpperCase() + key.slice(1))
    const existing = buckets.get(key)
    if (existing) {
      existing.items.push(item)
    } else {
      buckets.set(key, {key, title, items: [item]})
    }
  }
  const groups = [...buckets.values()]
  for (const group of groups) {
    group.items.sort((a, b) => entitySortOrder(entityOf(a), entityOf(b)))
  }
  groups.sort((a, b) => {
    const rankDiff = domainRank(a.key) - domainRank(b.key)
    if (rankDiff !== 0) return rankDiff
    return a.title < b.title ? -1 : a.title > b.title ? 1 : 0
  })
  return groups
}

export function formatVariant(name: string, payload: string): string {
  if (!payload || payload === 'unit') return name
  if (payload.startsWith('(')) return `${name}${payload}`
  return `${name} ${payload}`
}

export function hasRichVariants(variants: Record<string, string>): boolean {
  return Object.values(variants).some(payload => payload !== '' && payload !== 'unit')
}

export function errorEncodingLabel(flat: boolean): string {
  return flat ? 'Flat UniFFI error' : 'Structured UniFFI error'
}

export function compareRelationshipOrder(
  aKind: string,
  aTarget: string,
  bKind: string,
  bTarget: string,
): number {
  const rank = (kind: string) => (kind === 'bridges' ? 0 : kind === 'exposes' ? 1 : 2)
  const rankDiff = rank(aKind) - rank(bKind)
  if (rankDiff !== 0) return rankDiff
  return aTarget < bTarget ? -1 : aTarget > bTarget ? 1 : 0
}
