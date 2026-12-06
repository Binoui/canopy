package dev.canopy

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.LinkChoice
import uniffi.canopy_android.LinkOffer
import uniffi.canopy_android.TreeCard
import uniffi.canopy_android.TreeId

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun LinkSheet(offer: LinkOffer, dismiss: () -> Unit, choose: (LinkChoice) -> Unit) {
    val context = LocalContext.current
    val site = Uri.parse(offer.url).host.orEmpty()
    val pick = { choice: LinkChoice ->
        dismiss()
        choose(choice)
    }

    ModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteLetter(site, Modifier.size(36.dp))
                Column {
                    Text(
                        offer.text.ifBlank { site },
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(offer.url, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
            SheetAction("Later", primary = true) { pick(LinkChoice.LATER) }
            SheetAction("Open here") { pick(LinkChoice.OPEN) }
            SheetAction("Open in a new tree") { pick(LinkChoice.NEW_TREE) }
            SheetAction("Copy link") {
                context.getSystemService(ClipboardManager::class.java)
                    ?.setPrimaryClip(ClipData.newPlainText("Link", offer.url))
                dismiss()
            }
            SheetAction("Share link") {
                val share = Intent(Intent.ACTION_SEND)
                    .setType("text/plain")
                    .putExtra(Intent.EXTRA_TEXT, offer.url)
                dismiss()
                context.startActivity(Intent.createChooser(share, null))
            }
        }
    }
}

@Composable
private fun SheetAction(title: String, primary: Boolean = false, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        color = if (primary) colors.primaryContainer else colors.surfaceContainerLow,
        contentColor = if (primary) colors.onPrimaryContainer else colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Box(Modifier.padding(horizontal = 14.dp), contentAlignment = Alignment.CenterStart) {
            Text(title, style = MaterialTheme.typography.titleSmall)
        }
    }
}

@Composable
internal fun TreesScreen(trees: List<TreeCard>?, open: (TreeId) -> Unit, newTree: () -> Unit) {
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        Row(
            Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text("Trees", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.SemiBold)
            OutlinedButton(onClick = newTree) { Text("New tree") }
        }
        if (trees == null) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                CircularProgressIndicator()
            }
        } else {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                items(trees, key = { it.tree.id.rootUlid }) { card ->
                    TreeRow(card) { open(card.tree.id) }
                }
            }
        }
    }
}

@Composable
private fun TreeRow(card: TreeCard, open: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        onClick = open,
        modifier = Modifier.fillMaxWidth().heightIn(min = 64.dp),
        color = if (card.here) colors.primaryContainer else colors.surfaceContainerLow,
        contentColor = if (card.here) colors.onPrimaryContainer else colors.onSurface,
        shape = RoundedCornerShape(16.dp),
    ) {
        Row(
            Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SiteLetter(card.tree.site, Modifier.size(36.dp))
            Column(Modifier.weight(1f)) {
                Text(card.tree.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val pages = if (card.pages == 1u) "1 page" else "${card.pages} pages"
                Text("$pages · ${card.waiting} waiting", style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

@Composable
internal fun SiteLetter(site: String, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier,
        color = colors.surfaceContainerHigh,
        contentColor = colors.primary,
        shape = RoundedCornerShape(9.dp),
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(site.removePrefix("www.").take(1).uppercase(), fontWeight = FontWeight.Bold)
        }
    }
}
