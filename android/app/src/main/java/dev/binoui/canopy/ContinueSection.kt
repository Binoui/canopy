package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.PageId
import uniffi.canopy_android.ResumeCard
import uniffi.canopy_android.TreeId

@Composable
internal fun ContinueSection(
    cards: List<ResumeCard>,
    pictures: MapPictures,
    open: (TreeId, PageId) -> Unit,
    save: (TreeId, String) -> Unit,
) {
    var selected by rememberSaveable { mutableStateOf<String?>(null) }
    var hidden by rememberSaveable { mutableStateOf(false) }
    val card = cards.firstOrNull { it.tree.id.rootUlid == selected } ?: cards.first()
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    Column(Modifier.widthIn(max = 540.dp).fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Continue", Modifier.weight(1f).padding(start = 4.dp), style = type.titleSmall)
            TextButton(onClick = { hidden = !hidden }) { Text(if (hidden) "Show" else "Hide") }
        }
        if (hidden) return@Column
        Surface(shape = RoundedCornerShape(16.dp), color = colors.surfaceContainer) {
            Column(Modifier.fillMaxWidth().padding(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Column(Modifier.weight(1f)) {
                        Text(card.tree.name, style = type.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text(listOfNotNull(card.device, card.whenLabel).joinToString(" · "),
                            color = colors.onSurfaceVariant, style = type.bodySmall)
                    }
                    Button(onClick = { open(card.tree.id, card.resume.id) }) {
                        Text(if (card.device == null) "Resume" else "Continue here", style = type.labelMedium)
                    }
                }
                TreeNote(card, save)
                val source = card.source
                if (source != null) {
                    ContinuePage(source, pictures, null, false) { open(card.tree.id, source.id) }
                } else {
                    ContinuePage(card.resume, pictures, "Last open", false) { open(card.tree.id, card.resume.id) }
                }
                card.excerpt?.let {
                    Text("“$it”", Modifier.padding(start = 32.dp, bottom = 5.dp), style = type.bodySmall,
                        color = colors.onSurfaceVariant, maxLines = 3, overflow = TextOverflow.Ellipsis)
                }
                if (source != null) {
                    ContinuePage(card.resume, pictures, "Last open", true) { open(card.tree.id, card.resume.id) }
                }
                card.related.forEach { page ->
                    ContinuePage(page, pictures, "Waiting", true) { open(card.tree.id, page.id) }
                }
                if (card.other.isNotEmpty()) {
                    Text("Elsewhere in this tree", Modifier.padding(top = 6.dp, start = 6.dp),
                        style = type.labelSmall, color = colors.onSurfaceVariant)
                    card.other.forEach { page ->
                        ContinuePage(page, pictures, "Waiting", false) { open(card.tree.id, page.id) }
                    }
                }
                val more = card.waiting.toInt() - card.related.size - card.other.size
                if (more > 0) Text("$more more waiting", Modifier.padding(start = 6.dp), style = type.bodySmall)
            }
        }
        cards.filter { it.tree.id != card.tree.id }.forEach { other ->
            Row(
                Modifier.fillMaxWidth().heightIn(min = 60.dp).clip(RoundedCornerShape(12.dp))
                    .clickable { selected = other.tree.id.rootUlid }.padding(horizontal = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                SiteIcon(pictures, other.resume.site, 23.dp)
                ShortLabel(other.tree.name, other.resume.displayName, Modifier.weight(1f))
                Column(horizontalAlignment = Alignment.End, modifier = Modifier.widthIn(max = 105.dp)) {
                    Text(other.device ?: other.whenLabel, style = type.labelSmall, maxLines = 1,
                        overflow = TextOverflow.Ellipsis, color = colors.onSurfaceVariant)
                    if (other.waiting > 0u) Text("${other.waiting} waiting", style = type.labelSmall, color = colors.primary)
                }
                Mark(Glyph.Forward, 14.dp, colors.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun ContinuePage(page: PageBadge, pictures: MapPictures, status: String?, child: Boolean, open: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val current = status == "Last open"
    Row(verticalAlignment = Alignment.CenterVertically) {
        if (child) Mark(Glyph.Branch, 17.dp, colors.onSurfaceVariant)
        Row(
            Modifier.weight(1f).heightIn(min = 46.dp).clip(RoundedCornerShape(9.dp))
                .then(if (current) Modifier.background(colors.primaryContainer) else Modifier)
                .clickable(onClick = open).padding(horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(7.dp),
        ) {
            SiteIcon(pictures, page.site, 19.dp)
            Text(page.displayName, Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyMedium, fontWeight = if (current) FontWeight.SemiBold else FontWeight.Normal)
            if (status != null) Text(status, style = MaterialTheme.typography.labelSmall,
                color = if (current) colors.onPrimaryContainer else colors.primary)
        }
    }
}

@Composable
private fun TreeNote(card: ResumeCard, save: (TreeId, String) -> Unit) {
    var editing by rememberSaveable(card.tree.id.rootUlid) { mutableStateOf(false) }
    Text(card.note ?: "Add a note", Modifier.fillMaxWidth().clickable { editing = true }
        .padding(vertical = 10.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary,
        maxLines = 3, overflow = TextOverflow.Ellipsis)
    if (editing) TreeNoteDialog(card.note.orEmpty(), dismiss = { editing = false }) {
        save(card.tree.id, it)
        editing = false
    }
}

@Composable
internal fun TreeNoteDialog(initial: String, dismiss: () -> Unit, save: (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Tree note") },
        text = {
            OutlinedTextField(
                value = text,
                onValueChange = { if (it.codePointCount(0, it.length) <= 160) text = it },
                singleLine = true,
                placeholder = { Text("Leave a note for later") },
                supportingText = { Text("Leave blank to remove the note") },
            )
        },
        confirmButton = { TextButton(onClick = { save(text) }) { Text("Save") } },
        dismissButton = { TextButton(onClick = dismiss) { Text("Cancel") } },
    )
}
