package dev.binoui.canopy

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.SurfaceLoginState
import uniffi.canopy_android.VaultSaveDecision
import uniffi.canopy_android.VaultSaveOffer

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AutofillBar(
    surfaceState: SurfaceLoginState?,
    handedOffSave: HandedOffSaveOffer? = null,
    onPickLogin: (surfaceId: Long, offerId: ULong, index: Int) -> Unit,
    onAnswerSave: (surfaceId: Long, offerId: ULong, decision: VaultSaveDecision) -> Unit,
    modifier: Modifier = Modifier,
) {
    val surfaceOffer = surfaceState?.saveOffer
    val activeSave: Pair<Long, VaultSaveOffer>? = when {
        surfaceState != null && surfaceOffer != null -> surfaceState.surfaceId.toLong() to surfaceOffer
        handedOffSave != null -> handedOffSave.surfaceId to handedOffSave.offer
        else -> null
    }
    val hasFillOffer = surfaceState != null && surfaceState.usernames.isNotEmpty()
    val lockedMessage = surfaceState?.locked
    if (activeSave == null && !hasFillOffer && lockedMessage == null) return

    var chooserOpen by remember(surfaceState?.surfaceId, surfaceState?.offerId) { mutableStateOf(false) }

    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        if (activeSave != null) {
            SaveOfferBanner(
                offer = activeSave.second,
                onSave = { onAnswerSave(activeSave.first, activeSave.second.id, VaultSaveDecision.SAVE) },
                onNever = { onAnswerSave(activeSave.first, activeSave.second.id, VaultSaveDecision.NEVER) },
                onNotNow = { onAnswerSave(activeSave.first, activeSave.second.id, VaultSaveDecision.NOT_NOW) },
            )
        }
        if (surfaceState != null && (hasFillOffer || lockedMessage != null)) {
            FillOfferBar(
                usernames = surfaceState.usernames,
                locked = lockedMessage,
                onPickSingle = {
                    onPickLogin(surfaceState.surfaceId.toLong(), surfaceState.offerId, 0)
                },
                onOpenChooser = { chooserOpen = true },
            )
        }
    }

    if (chooserOpen && surfaceState != null && surfaceState.usernames.size > 1) {
        ModalBottomSheet(onDismissRequest = { chooserOpen = false }) {
            Column(
                Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 20.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    "Choose login",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 4.dp),
                )
                LazyColumn(
                    Modifier.fillMaxWidth().heightIn(max = 320.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    itemsIndexed(surfaceState.usernames) { index, username ->
                        val label = username.ifBlank { "Saved login ${index + 1}" }
                        Surface(
                            onClick = {
                                chooserOpen = false
                                onPickLogin(surfaceState.surfaceId.toLong(), surfaceState.offerId, index)
                            },
                            modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerLow,
                            contentColor = MaterialTheme.colorScheme.onSurface,
                            shape = RoundedCornerShape(14.dp),
                        ) {
                            Box(
                                Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                Text(
                                    label,
                                    style = MaterialTheme.typography.titleSmall,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun FillOfferBar(
    usernames: List<String>,
    locked: String?,
    onPickSingle: () -> Unit,
    onOpenChooser: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerHigh,
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (usernames.isNotEmpty()) {
                val label = if (usernames.size == 1) {
                    val account = usernames[0].ifBlank { "saved login" }
                    "Fill $account"
                } else {
                    "Fill login (${usernames.size})"
                }
                Surface(
                    onClick = if (usernames.size == 1) onPickSingle else onOpenChooser,
                    modifier = Modifier.heightIn(min = 40.dp).semantics { contentDescription = label },
                    color = colors.primaryContainer,
                    contentColor = colors.onPrimaryContainer,
                    shape = RoundedCornerShape(20.dp),
                ) {
                    Box(
                        Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            label,
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            } else if (locked != null) {
                Text(
                    locked,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun SaveOfferBanner(
    offer: VaultSaveOffer,
    onSave: () -> Unit,
    onNever: () -> Unit,
    onNotNow: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val title = if (offer.update) {
        "Update password for ${offer.site}?"
    } else {
        "Save login for ${offer.site}?"
    }
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerHigh,
        contentColor = colors.onSurface,
    ) {
        Column(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (offer.username.isNotBlank()) {
                Text(
                    offer.username,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = onNotNow,
                    modifier = Modifier.heightIn(min = 40.dp),
                ) {
                    Text("Not now")
                }
                OutlinedButton(
                    onClick = onNever,
                    modifier = Modifier.heightIn(min = 40.dp),
                ) {
                    Text("Never for this site")
                }
                Button(
                    onClick = onSave,
                    modifier = Modifier.heightIn(min = 40.dp),
                ) {
                    Text("Save")
                }
            }
        }
    }
}
