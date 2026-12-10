import {useMemo} from 'react'
import {createStagedTimeline, current, isChanged} from '@githubnext/projections-sdk/kit'
import {
  CardGrid,
  ContentView,
  EmptyDomain,
  EntityCard,
  Fact,
  Facts,
  Group,
  Identifier,
  RelationshipItem,
  RelationshipList,
  ValueList,
} from '@githubnext/projections-sdk/kit/react'
import type {RendererProps, ValueItem, ViewOptions} from '@githubnext/projections-sdk/kit/react'
import {
  bridgeData,
  compareRelationshipOrder,
  errorEncodingLabel,
  formatVariant,
  groupByDomain,
  hasRichVariants,
  kindMeta,
} from './bridge.js'
import {DiffView} from './diff.js'

export const options: ViewOptions = {
  scope: {layout: 'subset'},
  subjectNoun: 'UniFFI bridge',
  nouns: {
    object: {singular: 'object', plural: 'objects'},
    method: {singular: 'method', plural: 'methods'},
    function: {singular: 'function', plural: 'functions'},
    record: {singular: 'record', plural: 'records'},
    enum: {singular: 'enum', plural: 'enums'},
    error: {singular: 'error', plural: 'errors'},
    'core-module': {singular: 'core module', plural: 'core modules'},
  },
}

export function View(props: RendererProps) {
  return props.diff ? <DiffView {...props} /> : <TimelineView {...props} />
}

function TimelineView(props: RendererProps) {
  const {model, schedule, progress, selectedId, onSelect} = props
  const timeline = useMemo(() => createStagedTimeline(model, schedule), [model, schedule])

  const groups = useMemo(
    () => groupByDomain(model.entities, row => (row.after ?? row.before)!),
    [model],
  )

  const relationshipsOf = useMemo(() => {
    const links = new Map<string, typeof model.relationships>()
    for (const link of model.relationships) {
      if (!isChanged(link)) continue
      const ends = [link.before?.from, link.before?.to].map(id => id && model.entityRow.before.get(id))
      ends.push(...[link.after?.from, link.after?.to].map(id => id && model.entityRow.after.get(id)))
      for (const id of new Set(ends)) if (id) links.set(id, [...(links.get(id) ?? []), link])
    }
    return links
  }, [model])

  const rowOf = useMemo(() => new Map(model.entities.map(row => [row.id, row])), [model])

  const {from, to, mix} = timeline.at(progress)
  const outgoing = useMemo(() => {
    const inStage = (index: number) => {
      const stage = timeline.stages[index]
      return stage ? timeline.relationships(stage) : []
    }
    const before = inStage(from)
    const after = inStage(to)
    const ids = new Set(after.map(link => link.row.id))
    const links = new Map<string, {link: (typeof after)[number]; presence: number}[]>()
    const add = (link: (typeof after)[number], presence: number) =>
      links.set(link.from, [...(links.get(link.from) ?? []), {link, presence}])
    for (const link of before) add(link, ids.has(link.row.id) ? 1 : 1 - mix)
    const kept = new Set(before.map(link => link.row.id))
    for (const link of after) if (!kept.has(link.row.id)) add(link, mix)
    for (const list of links.values()) {
      list.sort((a, b) => {
        const aRel = a.link.row.after ?? a.link.row.before
        const bRel = b.link.row.after ?? b.link.row.before
        const aTarget = rowOf.get(a.link.to)
        const bTarget = rowOf.get(b.link.to)
        return compareRelationshipOrder(
          aRel?.kind ?? '',
          (aTarget?.after ?? aTarget?.before)?.label ?? a.link.to,
          bRel?.kind ?? '',
          (bTarget?.after ?? bTarget?.before)?.label ?? b.link.to,
        )
      })
    }
    return links
  }, [timeline, from, to, mix, rowOf])

  if (!model.entities.length) return <EmptyDomain>This extraction has no UniFFI bridge entities.</EmptyDomain>

  return (
    <ContentView>
      {groups.map(group => (
        <Group key={group.key} title={group.title}>
          <CardGrid>
            {group.items.map(row => {
              const entity = current(row, timeline.local(row.id, progress))
              const data = bridgeData(entity)
              const {label: kindLabel, icon} = kindMeta(entity)
              const emphasis = isChanged(row)
                ? Math.max(props.emphasis(row), ...(relationshipsOf.get(row.id) ?? []).map(link => props.emphasis(link)))
                : 0
              const links = outgoing.get(row.id) ?? []

              const fields = data.fields ? Object.entries(data.fields).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)) : []
              const variants = data.variants ?? {}
              const variantItems: ValueItem[] = Object.keys(variants)
                .sort()
                .map(name => ({key: name, label: formatVariant(name, variants[name] ?? 'unit')}))

              const subtitle =
                entity.kind === 'object'
                  ? data.moduleFile
                  : (entity.kind === 'method' || entity.kind === 'function') && data.signature
                    ? data.signature
                    : entity.kind === 'error'
                      ? errorEncodingLabel(Boolean(data.flat))
                      : undefined
              const subtitleFont =
                entity.kind === 'object' || entity.kind === 'method' || entity.kind === 'function'
                  ? 'code'
                  : 'text'

              return (
                <EntityCard
                  key={row.id}
                  id={row.id}
                  kind={kindLabel}
                  icon={icon}
                  label={entity.label}
                  titleFont="code"
                  subtitle={subtitle}
                  subtitleFont={subtitleFont}
                  selected={selectedId === row.id}
                  onSelect={onSelect}
                  change={row}
                  emphasis={emphasis}
                  presence={timeline.presence(row.id, progress)}
                  joinsChanges={(relationshipsOf.get(row.id)?.length ?? 0) > 0}
                >
                  {entity.kind === 'record' && fields.length > 0 && (
                    <Facts labelFont="code" valueFont="code" label="Fields">
                      {fields.map(([fieldName, fieldType]) => (
                        <Fact key={fieldName} label={fieldName}>
                          {fieldType}
                        </Fact>
                      ))}
                    </Facts>
                  )}

                  {(entity.kind === 'enum' || entity.kind === 'error') && variantItems.length > 0 && (
                    <ValueList
                      label="Variants"
                      font="code"
                      layout={hasRichVariants(variants) ? 'stack' : 'inline'}
                      items={variantItems}
                    />
                  )}

                  {links.length > 0 && (
                    <RelationshipList>
                      {links.map(({link, presence}) => {
                        const target = rowOf.get(link.to)
                        const relationship = current(link.row, timeline.local(link.row.id, progress))
                        const targetName = target
                          ? current(target, timeline.local(target.id, progress)).label
                          : link.to
                        return (
                          <RelationshipItem
                            key={link.row.id}
                            id={link.row.id}
                            selected={selectedId === link.row.id}
                            onSelect={onSelect}
                            presence={presence}
                          >
                            <Identifier>{relationship.kind}</Identifier> → <Identifier>{targetName}</Identifier>
                          </RelationshipItem>
                        )
                      })}
                    </RelationshipList>
                  )}
                </EntityCard>
              )
            })}
          </CardGrid>
        </Group>
      ))}
    </ContentView>
  )
}
