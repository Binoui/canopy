package dev.binoui.canopy

import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.NoteVersion
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TreeId

internal class NoteDraft(val page: PageId) {
    var text by mutableStateOf("")
    var versions by mutableStateOf(emptyList<NoteVersion>())
        private set
    var pending by mutableStateOf(false)
    var error by mutableStateOf<String?>(null)
    private var base by mutableStateOf<NoteVersion?>(null)
    private var reviewed: List<String>? = null
    val dirty get() = base?.let { it.text != text || reviewed != null } == true
    val revisions get() = reviewed ?: listOf(checkNotNull(base).revision)

    fun refresh(incoming: List<NoteVersion>) {
        if (pending || dirty) return
        versions = incoming
        val current = incoming.first()
        if (base?.revision != current.revision) {
            base = current
            text = current.text
        }
        error = null
    }

    fun resolve(seen: List<NoteVersion>, merged: String) {
        reviewed = seen.map { it.revision }
        text = merged
    }

    fun failed(message: String) {
        reviewed = null
        pending = false
        error = message
    }

    fun saved(version: NoteVersion) {
        base = version
        reviewed = null
        pending = false
        error = null
    }
}

private val webLink = Regex("""https?://[^\s<>"']+""", RegexOption.IGNORE_CASE)

internal fun noteLinks(text: String): List<String> = webLink.findAll(text)
    .map { it.value.trimEnd('.', ',', '!', '?', ';', ':', ')', ']', '}') }
    .distinct().toList()

@Composable
internal fun NoteTab(browser: BrowserController, page: PageId, tree: TreeId, revision: ULong) {
    val draft = remember(browser, page) { browser.noteDraft(page) }
    var reviewing by remember { mutableStateOf<List<NoteVersion>?>(null) }
    var showHistory by remember(page) { mutableStateOf(false) }
    var retry by remember { mutableStateOf(0) }
    LaunchedEffect(revision, retry) {
        browser.readWorkspace { noteVersions(page) }
            .onSuccess(draft::refresh)
            .onFailure { draft.error = it.message ?: "Could not read the note." }
    }
    DisposableEffect(draft) { onDispose { browser.leaveNote(draft) } }
    LaunchedEffect(draft.text, draft.pending) {
        if (draft.dirty && !draft.pending && draft.error == null) {
            delay(350)
            browser.saveNote(draft)
        }
    }
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 6.dp)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 40.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            val error = draft.error
            if (error != null) {
                Text(error, Modifier.weight(1f), color = colors.error, style = MaterialTheme.typography.bodySmall)
                TextButton(onClick = { if (draft.dirty) browser.saveNote(draft) else retry++ }) { Text("Retry") }
            } else if (draft.versions.isNotEmpty()) {
                Text(
                    if (draft.dirty || draft.pending) "Saving…" else "Saved on this device",
                    Modifier.weight(1f), color = colors.onSurfaceVariant, style = MaterialTheme.typography.labelMedium,
                )
                TextButton(enabled = !draft.dirty && !draft.pending, onClick = { showHistory = true }) {
                    Text("History")
                }
                if (draft.versions.size > 1) {
                    TextButton(enabled = !draft.dirty && !draft.pending, onClick = { reviewing = draft.versions }) {
                        Text("Review ${draft.versions.size} versions")
                    }
                }
            }
        }
        if (draft.versions.isEmpty()) {
            if (draft.error == null) CircularProgressIndicator()
            return@Column
        }
        val focus = remember { FocusRequester() }
        LaunchedEffect(page) { if (draft.text.isEmpty()) focus.requestFocus() }
        BasicTextField(
            value = draft.text,
            onValueChange = { draft.text = it; draft.error = null },
            textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
            cursorBrush = SolidColor(colors.primary),
            modifier = Modifier.weight(1f).fillMaxWidth().focusRequester(focus).semantics { contentDescription = "Note text" },
            decorationBox = { field ->
                Box {
                    if (draft.text.isEmpty()) Text("Write a note", color = colors.onSurfaceVariant)
                    field()
                }
            },
        )
        val links = remember(draft.text) { noteLinks(draft.text) }
        if (links.isNotEmpty()) {
            LazyRow {
                items(links, key = { it }) { link ->
                    TextButton(onClick = {
                        browser.saveNote(draft)
                        browser.send(BrowserInput.Pick(OmniboxPick.Navigate(link, AddressScope.Branch(tree, page))))
                    }) {
                        Mark(Glyph.Outward, 16.dp, colors.primary)
                        Text(link, Modifier.widthIn(max = 240.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }
    if (showHistory) {
        var history by remember(page) { mutableStateOf<List<String>?>(null) }
        LaunchedEffect(page) {
            browser.readWorkspace { noteHistory(page) }.onSuccess { history = it }
                .onFailure {
                    draft.error = it.message ?: "Could not read the edit history."
                    showHistory = false
                }
        }
        AlertDialog(
            onDismissRequest = { showHistory = false },
            title = { Text("Edits on this device") },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    val entries = history
                    if (entries == null) CircularProgressIndicator()
                    else if (entries.isEmpty()) Text("No previous edits.")
                    else entries.forEach { text ->
                        Text(text.ifEmpty { "Empty note" }, style = MaterialTheme.typography.bodyMedium)
                        TextButton(onClick = {
                            draft.text = text
                            draft.error = null
                            browser.saveNote(draft)
                            showHistory = false
                        }) { Text("Restore this edit") }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { showHistory = false }) { Text("Close") } },
        )
    }
    reviewing?.let { versions ->
        ReviewVersions(versions, dismiss = { reviewing = null }) { merged ->
            draft.resolve(versions, merged)
            browser.saveNote(draft)
            reviewing = null
        }
    }
}

@Composable
private fun ReviewVersions(versions: List<NoteVersion>, dismiss: () -> Unit, save: (String) -> Unit) {
    var merged by remember { mutableStateOf(versions.first().text) }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Review offline edits") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                versions.forEachIndexed { index, version ->
                    Text("Version ${index + 1}", style = MaterialTheme.typography.labelLarge)
                    Text(version.text)
                    TextButton(onClick = { merged = version.text }) { Text("Use this version") }
                }
                OutlinedTextField(
                    value = merged, onValueChange = { merged = it },
                    label = { Text("Text to keep") }, minLines = 3,
                )
            }
        },
        confirmButton = { TextButton(onClick = { save(merged) }) { Text("Replace reviewed versions") } },
        dismissButton = { TextButton(onClick = dismiss) { Text("Cancel") } },
    )
}
