import {useMemo} from 'react'
import {diffModel, formatValue, isChanged} from '@githubnext/projections-sdk/kit'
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
  ValueChange,
  ValueList,
} from '@githubnext/projections-sdk/kit/react'
import type {DiffEntity, DiffRelationship} from '@githubnext/projections-sdk/kit'
import type {RendererProps, ValueItem} from '@githubnext/projections-sdk/kit/react'
import {
  bridgeData,
  compareRelationshipOrder,
  errorEncodingLabel,
  formatVariant,
  groupByDomain,
  hasRichVariants,
  kindMeta,
} from './bridge.js'

function diffVariantItems(
  beforeMap: Record<string, string>,
  afterMap: Record<string, string>,
  showChanges: boolean,
): ValueItem[] {
  const keys = showChanges
    ? [...new Set([...Object.keys(beforeMap), ...Object.keys(afterMap)])].sort()
    : Object.keys(afterMap).sort()
  return keys.map(name => {
    const oldPayload = beforeMap[name]
    const newPayload = afterMap[name]
    if (!showChanges) {
      return {key: name, label: formatVariant(name, newPayload ?? oldPayload ?? 'unit')}
    }
    if (oldPayload === undefined && newPayload !== undefined) {
      return {key: name, label: formatVariant(name, newPayload), change: 'added'}
    }
    if (oldPayload !== undefined && newPayload === undefined) {
      return {key: name, label: formatVariant(name, oldPayload), change: 'removed'}
    }
    if (oldPayload !== newPayload) {
      return {
        key: name,
        label: formatVariant(name, newPayload ?? 'unit'),
        was: formatVariant(name, oldPayload ?? 'unit'),
        change: 'modified',
      }
    }
    return {key: name, label: formatVariant(name, newPayload ?? 'unit')}
  })
}

function DiffEntityBody({
  item,
  emphasis,
  links,
  targetLabel,
  selectedId,
  onSelect,
  linkEmphasis,
}: {
  item: DiffEntity
  emphasis: number
  links: readonly DiffRelationship[]
  targetLabel: (id: string) => string
  selectedId: string | null
  onSelect: (id: string) => void
  linkEmphasis: (part: DiffRelationship) => number
}) {
  const entity = item.entity
  const afterData = bridgeData(entity)
  const beforeData = item.before ? bridgeData(item.before) : undefined
  const isModified = item.change === 'modified' && beforeData !== undefined

  const beforeFields = beforeData?.fields ?? {}
  const afterFields = afterData.fields ?? {}
  const fieldKeys = isModified
    ? [...new Set([...Object.keys(beforeFields), ...Object.keys(afterFields)])].sort()
    : Object.keys(afterFields).sort()

  const beforeVariants = beforeData?.variants ?? {}
  const afterVariants = afterData.variants ?? {}
  const variantItems =
    entity.kind === 'enum' || entity.kind === 'error'
      ? diffVariantItems(beforeVariants, afterVariants, isModified)
      : []
  const richVariants = hasRichVariants(afterVariants) || (isModified && hasRichVariants(beforeVariants))

  const moduleChanged = isModified && beforeData.moduleFile !== afterData.moduleFile
  const flatChanged = isModified && entity.kind === 'error' && beforeData.flat !== afterData.flat

  return (
    <>
      {entity.kind === 'object' && moduleChanged && (
        <Facts>
          <Fact label="Module" font="code">
            <ValueChange
              variant="text"
              font="code"
              limit={false}
              before={beforeData.moduleFile}
              after={afterData.moduleFile}
            />
          </Fact>
        </Facts>
      )}

      {entity.kind === 'record' && fieldKeys.length > 0 && (
        <Facts labelFont="code" valueFont="code" label="Fields">
          {fieldKeys.map(fieldName => {
            const oldType = beforeFields[fieldName]
            const newType = afterFields[fieldName]
            if (isModified && oldType === undefined && newType !== undefined) {
              return (
                <Fact key={fieldName} label={fieldName} change="added" emphasis={emphasis}>
                  {newType}
                </Fact>
              )
            }
            if (isModified && oldType !== undefined && newType === undefined) {
              return (
                <Fact key={fieldName} label={fieldName} change="removed" emphasis={emphasis}>
                  {oldType}
                </Fact>
              )
            }
            if (isModified && oldType !== newType) {
              return (
                <Fact key={fieldName} label={fieldName}>
                  <ValueChange variant="text" font="code" limit={false} before={oldType} after={newType} />
                </Fact>
              )
            }
            return (
              <Fact key={fieldName} label={fieldName}>
                {newType ?? oldType}
              </Fact>
            )
          })}
        </Facts>
      )}

      {flatChanged && (
        <Facts>
          <Fact label="Encoding">
            <ValueChange
              variant="text"
              before={errorEncodingLabel(Boolean(beforeData.flat))}
              after={errorEncodingLabel(Boolean(afterData.flat))}
            />
          </Fact>
        </Facts>
      )}

      {(entity.kind === 'enum' || entity.kind === 'error') && variantItems.length > 0 && (
        <ValueList
          label="Variants"
          font="code"
          layout={richVariants ? 'stack' : 'inline'}
          items={variantItems}
          emphasis={isModified ? emphasis : 0}
        />
      )}

      {links.length > 0 && (
        <RelationshipList>
          {links.map(part => (
            <RelationshipItem
              key={part.key}
              id={part.id}
              selected={selectedId === part.id}
              onSelect={onSelect}
              mark={part.change}
              emphasis={linkEmphasis(part)}
              {...(part.change !== 'unchanged' ? {changeText: part.change} : {})}
            >
              <Identifier>{part.relationship.kind}</Identifier> → <Identifier>{targetLabel(part.to)}</Identifier>
            </RelationshipItem>
          ))}
        </RelationshipList>
      )}
    </>
  )
}

export function DiffView(props: RendererProps) {
  const {model, selectedId, onSelect} = props
  const diff = useMemo(() => diffModel(model), [model])

  const groups = useMemo(() => groupByDomain(diff.entities, item => item.entity), [diff])

  const outgoing = useMemo(() => {
    const links = new Map<string, DiffRelationship[]>()
    for (const part of diff.relationships) {
      links.set(part.from, [...(links.get(part.from) ?? []), part])
    }
    for (const list of links.values()) {
      list.sort((a, b) =>
        compareRelationshipOrder(
          a.relationship.kind,
          diff.entity(a.to)?.entity.label ?? a.to,
          b.relationship.kind,
          diff.entity(b.to)?.entity.label ?? b.to,
        ),
      )
    }
    return links
  }, [diff])

  const changedEndpoints = useMemo(() => {
    const ids = new Set<string>()
    for (const part of diff.relationships) {
      if (part.change !== 'unchanged') {
        ids.add(part.from)
        ids.add(part.to)
      }
    }
    return ids
  }, [diff])

  if (!diff.entities.length) return <EmptyDomain>Neither revision has UniFFI bridge entities.</EmptyDomain>

  const targetLabel = (id: string) => diff.entity(id)?.entity.label ?? id
  const linkEmphasis = (part: DiffRelationship) => (isChanged(part.row) ? props.emphasis(part.row) : 0)

  return (
    <ContentView>
      {groups.map(group => (
        <Group key={group.key} title={group.title}>
          <CardGrid>
            {group.items.map(item => {
              const entity = item.entity
              const data = bridgeData(entity)
              const beforeData = item.before ? bridgeData(item.before) : undefined
              const isModified = item.change === 'modified' && beforeData !== undefined
              const emphasis = isChanged(item.row) ? props.emphasis(item.row) : 0
              const {label: kindLabel, icon} = kindMeta(entity)
              const labelField = item.fields.find(field => field.source === 'entity' && field.key === 'label')
              const links = outgoing.get(item.id) ?? []

              const signatureChanged = isModified && beforeData.signature !== data.signature
              const subtitle =
                entity.kind === 'object' && !(isModified && beforeData.moduleFile !== data.moduleFile)
                  ? data.moduleFile
                  : (entity.kind === 'method' || entity.kind === 'function') && data.signature
                    ? signatureChanged
                      ? (
                        <ValueChange
                          variant="text"
                          font="code"
                          limit={false}
                          before={beforeData.signature}
                          after={data.signature}
                        />
                      )
                      : data.signature
                    : entity.kind === 'error' && !(isModified && beforeData.flat !== data.flat)
                      ? errorEncodingLabel(Boolean(data.flat))
                      : undefined
              const subtitleFont =
                entity.kind === 'object' || entity.kind === 'method' || entity.kind === 'function'
                  ? 'code'
                  : 'text'

              return (
                <EntityCard
                  key={item.id}
                  id={item.id}
                  kind={kindLabel}
                  icon={icon}
                  label={
                    labelField ? (
                      <ValueChange
                        layout="inline"
                        font="code"
                        before={formatValue(labelField.before)}
                        after={formatValue(labelField.after)}
                      />
                    ) : (
                      entity.label
                    )
                  }
                  titleFont="code"
                  subtitle={subtitle}
                  subtitleFont={subtitleFont}
                  selected={selectedId === item.id}
                  onSelect={onSelect}
                  change={item.row}
                  emphasis={emphasis}
                  mark={item.change}
                  joinsChanges={changedEndpoints.has(item.id)}
                >
                  <DiffEntityBody
                    item={item}
                    emphasis={emphasis}
                    links={links}
                    targetLabel={targetLabel}
                    selectedId={selectedId}
                    onSelect={onSelect}
                    linkEmphasis={linkEmphasis}
                  />
                </EntityCard>
              )
            })}
          </CardGrid>
        </Group>
      ))}
    </ContentView>
  )
}
