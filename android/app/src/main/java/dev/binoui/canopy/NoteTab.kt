package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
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

/** A note to write in, which saves itself. */
@Composable
internal fun NoteTab(chrome: Chrome, page: PageId, tree: TreeId, revision: ULong) {
    val browser = chrome.browser
    val draft = remember(browser, page) { browser.noteDraft(page) }
    var reviewing by remember { mutableStateOf<List<NoteVersion>?>(null) }
    var showHistory by remember { mutableStateOf(false) }
    var retry by remember { mutableIntStateOf(0) }
    LaunchedEffect(revision, retry) {
        browser.readWorkspace { noteVersions(page) }
            .onSuccess(draft::refresh)
            .onFailure { draft.error = it.message ?: "Could not read the note." }
    }
    DisposableEffect(draft) {
        browser.enterNote(draft)
        onDispose { browser.leaveNote(draft) }
    }
    LaunchedEffect(draft.text, draft.pending) {
        if (draft.dirty && !draft.pending && draft.error == null) {
            delay(350)
            browser.saveNote(draft)
        }
    }
    val again = { if (draft.dirty) browser.saveNote(draft) else retry++ }
    if (draft.versions.isEmpty()) {
        Column(
            Modifier.fillMaxSize().background(palette.bg).padding(24.dp), Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            Alignment.CenterHorizontally,
        ) {
            val error = draft.error
            if (error == null) CircularProgressIndicator() else {
                Text(error, color = palette.text, fontSize = 15.sp)
                TextButton(onClick = { again() }) { Text("Try again") }
            }
        }
        return
    }
    val colors = palette
    val context = LocalContext.current
    Column(Modifier.fillMaxSize().background(colors.bg)) {
        // Its colours are set once, so another theme gets another editor.
        val paper = remember(draft, colors) {
            NotePaper(context, NoteEditor(context, colors) { text ->
                draft.text = text
                draft.error = null
            })
        }
        key(paper) { AndroidView({ paper }, Modifier.weight(1f).fillMaxWidth()) { it.editor.show(draft.text) } }
        LaunchedEffect(paper) { if (draft.text.isEmpty()) paper.editor.type() }
        val links = remember(draft.text) { noteLinks(draft.text) }
        if (links.isNotEmpty()) Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 10.dp),
        ) {
            links.forEach { link ->
                NoteLink(link) {
                    browser.saveNote(draft)
                    browser.send(BrowserInput.Pick(OmniboxPick.Navigate(link, AddressScope.Branch(tree, page))))
                }
            }
        }
        val quiet = !draft.dirty && !draft.pending
        Kit {
            MarkButton(Glyph.AddTask, "Add checklist item", paper.editor::addTask, area = BarButtonArea, tint = colors.ink)
            MarkButton(
                Glyph.Image, "Add image", { chrome.pickImage(AddressScope.Branch(tree, page)) }, area = BarButtonArea, tint = colors.ink,
            )
            MarkButton(
                Glyph.History, "Edits on this device", { showHistory = true }, area = BarButtonArea, size = 21.dp, tint = colors.ink,
                enabled = quiet,
            )
            val error = draft.error
            when {
                error != null -> {
                    KitStatus(error, Modifier.weight(1f), danger = true)
                    TextButton(onClick = { again() }) { Text("Retry") }
                }
                draft.versions.size > 1 -> {
                    KitStatus(if (quiet) "" else "Saving…", Modifier.weight(1f))
                    TextButton(onClick = { reviewing = draft.versions }, enabled = quiet) { Text("Review ${draft.versions.size} versions") }
                }
                else -> KitStatus(if (quiet) "Saved" else "Saving…", Modifier.weight(1f))
            }
        }
    }
    if (showHistory) NoteEdits(browser, page, { showHistory = false }) { text ->
        draft.text = text
        draft.error = null
        browser.saveNote(draft)
        showHistory = false
    }
    reviewing?.let { versions ->
        ReviewVersions(versions, dismiss = { reviewing = null }) { merged ->
            draft.resolve(versions, merged)
            browser.saveNote(draft)
            reviewing = null
        }
    }
}

internal val KitHeight = 49.dp

/** What can be done with a note or an image, below it. */
@Composable
internal fun Kit(content: @Composable RowScope.() -> Unit) {
    val colors = palette
    Row(
        Modifier.fillMaxWidth().height(KitHeight).background(colors.chrome).drawBehind {
            val line = 1.dp.toPx()
            drawLine(colors.line, Offset(0f, line / 2), Offset(size.width, line / 2), line)
        }.padding(start = 6.dp, top = 1.dp, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically, content = content,
    )
}

@Composable
internal fun KitStatus(text: String, modifier: Modifier = Modifier, danger: Boolean = false) = Text(
    text, modifier.padding(horizontal = 12.dp), color = if (danger) palette.danger else palette.muted, fontSize = 13.5.sp,
    lineHeight = 17.sp, textAlign = TextAlign.End, maxLines = 2, overflow = TextOverflow.Ellipsis,
)

@Composable
private fun NoteLink(link: String, open: () -> Unit) {
    Row(
        Modifier.height(44.dp).clip(CircleShape).clickable(role = Role.Button, onClick = open).padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(Glyph.Outward, 18.dp, palette.ink)
        Text(
            link.substringAfter("://").removePrefix("www.").trimEnd('/'), Modifier.widthIn(max = 240.dp), color = palette.ink,
            fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun NoteEdits(browser: BrowserController, page: PageId, dismiss: () -> Unit, restore: (String) -> Unit) {
    var read by remember { mutableStateOf<Result<List<String>>?>(null) }
    LaunchedEffect(page) { read = browser.readWorkspace { noteHistory(page) } }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Edits on this device") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                val edits = read?.getOrNull()
                when {
                    read == null -> Box(Modifier.fillMaxWidth().padding(16.dp), Alignment.Center) { CircularProgressIndicator() }
                    edits == null -> Text(read?.exceptionOrNull()?.message ?: "Could not read the edits.")
                    edits.isEmpty() -> Text("No earlier edits.")
                    else -> edits.forEachIndexed { index, text ->
                        if (index > 0) HorizontalDivider(Modifier.padding(bottom = 12.dp), color = palette.line)
                        Text(text.ifBlank { "Empty note" }, maxLines = 8, overflow = TextOverflow.Ellipsis)
                        TextButton(onClick = { restore(text) }, Modifier.align(Alignment.End)) { Text("Restore") }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = dismiss) { Text("Close") } },
    )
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
