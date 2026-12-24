package dev.binoui.canopy

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.NamedSession
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.WorkspaceAction

internal data class SessionSection<T>(val session: NamedSession?, val heading: String?, val trees: List<T>)

internal fun <T> sessionSections(
    rows: List<T>,
    sessions: List<NamedSession>,
    treeId: (T) -> TreeId,
): List<SessionSection<T>> {
    val membership = buildMap { sessions.forEach { group -> group.trees.forEach { put(it, group) } } }
    val sections = rows.groupBy { membership[treeId(it)]?.id }
    return sections.values.map { trees ->
        val session = membership[treeId(trees.first())]
        val heading = session?.title ?: "Other trees".takeIf { sections.size > 1 }
        SessionSection(session, heading, trees)
    }
}

@Composable
internal fun SessionTitle(title: String) {
    Text(
        title, Modifier.fillMaxWidth().padding(start = 8.dp, top = 14.dp, bottom = 4.dp)
            .semantics { heading() },
        style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary,
    )
}

private enum class SessionEdit { Move, Create, Rename, Ungroup }

@Composable
internal fun SessionEditor(
    tree: TreeBadge,
    sessions: List<NamedSession>,
    dismiss: () -> Unit,
    submit: (WorkspaceAction) -> Unit,
) {
    val group = sessions.firstOrNull { tree.id in it.trees }
    var mode by remember(tree.id, group?.id) { mutableStateOf(SessionEdit.Move) }
    var name by remember(mode) { mutableStateOf(if (mode == SessionEdit.Rename) group?.title.orEmpty() else "") }
    val title = when (mode) {
        SessionEdit.Move -> "Session for ${tree.name}"
        SessionEdit.Create -> "New session"
        SessionEdit.Rename -> "Rename session"
        SessionEdit.Ungroup -> "Ungroup ${group?.title}?"
    }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                when (mode) {
                    SessionEdit.Move -> {
                        if (group != null) {
                            Text(group.title, color = MaterialTheme.colorScheme.primary)
                            TextButton(onClick = { mode = SessionEdit.Rename }) { Text("Rename session") }
                            TextButton(onClick = { submit(WorkspaceAction.MoveTree(tree.id, null)) }) {
                                Text("Remove this tree from session")
                            }
                            TextButton(onClick = { submit(WorkspaceAction.KeepSessionImages(group.id, !group.keepImages)) }) {
                                Text(if (group.keepImages) "Stop keeping session images offline" else "Keep session images offline")
                            }
                            TextButton(onClick = { mode = SessionEdit.Ungroup }) { Text("Ungroup all trees") }
                        }
                        TextButton(onClick = { mode = SessionEdit.Create }) { Text("New session") }
                        sessions.filter { it.id != group?.id }.forEach { destination ->
                            TextButton(onClick = { submit(WorkspaceAction.MoveTree(tree.id, destination.id)) }) {
                                Text("Move to ${destination.title}")
                            }
                        }
                    }
                    SessionEdit.Ungroup -> Text("All trees will stay available separately on your devices.")
                    SessionEdit.Create, SessionEdit.Rename -> OutlinedTextField(
                        value = name, onValueChange = { name = it }, singleLine = true,
                        label = { Text("Session name") },
                    )
                }
            }
        },
        confirmButton = {
            when (mode) {
                SessionEdit.Move -> Unit
                SessionEdit.Ungroup -> TextButton(onClick = { group?.let { submit(WorkspaceAction.Ungroup(it.id)) } }) {
                    Text("Ungroup")
                }
                SessionEdit.Create, SessionEdit.Rename -> TextButton(enabled = name.isNotBlank(), onClick = {
                    if (mode == SessionEdit.Create) submit(WorkspaceAction.NewSession(tree.id, name.trim()))
                    else group?.let { submit(WorkspaceAction.RenameSession(it.id, name.trim())) }
                }) { Text("Save") }
            }
        },
        dismissButton = { TextButton(onClick = dismiss) { Text("Cancel") } },
    )
}
