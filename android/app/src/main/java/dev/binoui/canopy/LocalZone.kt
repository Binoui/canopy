package dev.binoui.canopy

import java.time.Instant
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.ZonedDateTime
import java.time.zone.ZoneOffsetTransition
import uniffi.canopy_android.LocalZone
import uniffi.canopy_android.ZoneChange

private const val LOOKBACK_YEARS = 40L
private const val MAX_PAST_TRANSITIONS = 400
private const val FUTURE_TRANSITIONS = 2

internal fun localZone(zone: ZoneId = ZoneId.systemDefault(), now: Instant = Instant.now()): LocalZone {
    val rules = zone.rules
    val oldest = ZonedDateTime.ofInstant(now, ZoneOffset.UTC).minusYears(LOOKBACK_YEARS).toInstant()

    val past = ArrayList<ZoneOffsetTransition>()
    var cursor = now.plusNanos(1)
    while (past.size < MAX_PAST_TRANSITIONS) {
        val previous = rules.previousTransition(cursor) ?: break
        if (!previous.instant.isBefore(cursor) || previous.instant.isBefore(oldest)) break
        past.add(previous)
        cursor = previous.instant
    }
    past.reverse()

    val future = ArrayList<ZoneOffsetTransition>(FUTURE_TRANSITIONS)
    cursor = now
    repeat(FUTURE_TRANSITIONS) {
        val next = rules.nextTransition(cursor) ?: return@repeat
        if (!next.instant.isAfter(cursor)) return@repeat
        future.add(next)
        cursor = next.instant
    }

    val transitions = ArrayList<ZoneOffsetTransition>(past.size + future.size)
    transitions.addAll(past)
    transitions.addAll(future)
    if (transitions.isEmpty()) {
        return LocalZone(
            beforeSeconds = rules.getOffset(now).totalSeconds,
            changes = emptyList(),
        )
    }

    val changes = ArrayList<ZoneChange>(transitions.size)
    for (transition in transitions) {
        val change = ZoneChange(
            atMs = transition.instant.toEpochMilli(),
            offsetSeconds = transition.offsetAfter.totalSeconds,
        )
        if (changes.isNotEmpty() && changes.last().atMs == change.atMs) {
            changes[changes.lastIndex] = change
        } else {
            changes.add(change)
        }
    }
    return LocalZone(
        beforeSeconds = transitions.first().offsetBefore.totalSeconds,
        changes = changes,
    )
}
