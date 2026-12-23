package dev.binoui.canopy

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import uniffi.canopy_android.LocalProfile
import uniffi.canopy_android.ThemeMode

@Composable
private fun ProfileAvatar(profile: LocalProfile) {
    val color = Color(profile.color.toInt() or 0xff000000.toInt())
    Box(
        Modifier.size(32.dp).background(color, CircleShape).clearAndSetSemantics {},
        contentAlignment = Alignment.Center,
    ) {
        Text(
            profile.name.take(profile.name.offsetByCodePoints(0, 1)).uppercase(),
            color = if (color.luminance() > 0.18f) Color.Black else Color.White,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
        )
    }
}

internal val LocalProfileHost = staticCompositionLocalOf<ProfileHost> { error("Missing profile host") }

@Composable
internal fun ProfileButton() {
    val host = LocalProfileHost.current
    val registry = host.registry ?: return
    val current = registry.profiles.single { it.id == registry.activeId }
    Box(
        Modifier.size(48.dp).clip(CircleShape)
            .clickable(role = Role.Button, onClick = host::showPicker)
            .semantics { contentDescription = "Switch profile, ${current.name}" },
        contentAlignment = Alignment.Center,
    ) {
        ProfileAvatar(current)
    }
}

@Composable
internal fun ProfileChooser(host: ProfileHost) {
    val screen = host.screen
    val theme = screen.browser?.frame?.collectAsState()?.value?.theme ?: ThemeMode.SYSTEM
    CanopyTheme(Appearance.dark(theme, isSystemInDarkTheme())) {
        if (screen.browser != null) {
            Dialog(
                onDismissRequest = host::dismissPicker,
                properties = DialogProperties(usePlatformDefaultWidth = false),
            ) {
                Box(
                    Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surfaceContainerLow).safeDrawingPadding(),
                    contentAlignment = Alignment.Center,
                ) {
                    ProfileCard(host)
                }
            }
        } else {
            Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surfaceContainerLow) {
                Box(Modifier.safeDrawingPadding(), contentAlignment = Alignment.Center) {
                    if (screen is ProfileScreen.Opening) CircularProgressIndicator() else ProfileCard(host)
                }
            }
        }
    }
}

private data class EditProfile(val profile: LocalProfile?)

@Composable
private fun ProfileCard(host: ProfileHost) {
    val registry = host.registry
    val colors = MaterialTheme.colorScheme
    val enabled = !host.busy
    val browsing = host.screen.browser != null
    var edit by remember { mutableStateOf<EditProfile?>(null) }
    val editor = edit
    Surface(
        modifier = Modifier.widthIn(max = 456.dp).fillMaxWidth().padding(16.dp),
        shape = RoundedCornerShape(24.dp),
    ) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (editor != null) {
                ProfileEditor(editor.profile, cancel = { edit = null }) { name ->
                    edit = null
                    if (editor.profile == null) host.create(name) else host.rename(editor.profile.id, name)
                }
                return@Column
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (browsing) "Switch profile" else "Choose a profile",
                    Modifier.weight(1f).padding(horizontal = 8.dp, vertical = 6.dp),
                    style = MaterialTheme.typography.titleLarge,
                )
                if (browsing) MarkButton(Glyph.Close, "Close profiles", host::dismissPicker)
            }
            host.error?.let { Text(it, color = colors.error) }
            if (registry == null) {
                Button(onClick = host::start, enabled = enabled) { Text("Retry") }
                return@Column
            }
            if (!host.multiProfile) Text(UPDATE_WEBVIEW, color = colors.onSurfaceVariant)
            registry.profiles.forEach { profile ->
                val selected = registry.activeId == profile.id
                val available = profile.canOpen(host.multiProfile)
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp))
                        .background(if (selected) colors.primaryContainer else Color.Transparent),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        Modifier.weight(1f).heightIn(min = 60.dp)
                            .clickable(enabled && available, role = Role.Button) { host.choose(profile) }
                            .padding(horizontal = 10.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        ProfileAvatar(profile)
                        ShortLabel(
                            profile.name,
                            when {
                                !available -> "Unavailable"
                                selected && browsing -> "Current profile"
                                selected -> "Last used"
                                else -> null
                            },
                            Modifier.weight(1f),
                            selected,
                        )
                    }
                    TextButton(onClick = { edit = EditProfile(profile) }, enabled = enabled && available) {
                        Text("Rename", Modifier.semantics { contentDescription = "Rename ${profile.name}" })
                    }
                }
            }
            TextButton(onClick = { edit = EditProfile(null) }, enabled = enabled && host.multiProfile) {
                Text("Create profile")
            }
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Ask at startup", Modifier.weight(1f))
                Switch(
                    checked = registry.askOnStartup,
                    onCheckedChange = host::askAtStartup,
                    enabled = enabled,
                    modifier = Modifier.semantics { contentDescription = "Ask at startup" },
                )
            }
        }
    }
}

@Composable
private fun ProfileEditor(profile: LocalProfile?, cancel: () -> Unit, save: (String) -> Unit) {
    var name by remember { mutableStateOf(profile?.name.orEmpty()) }
    val focus = remember { FocusRequester() }
    val submit = { if (name.isNotBlank()) save(name.trim()) }
    BackHandler(onBack = cancel)
    Text(if (profile == null) "Create profile" else "Rename profile", style = MaterialTheme.typography.titleLarge)
    OutlinedTextField(
        value = name,
        onValueChange = { name = it },
        label = { Text("Profile name") },
        singleLine = true,
        modifier = Modifier.fillMaxWidth().focusRequester(focus),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { submit() }),
    )
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
        TextButton(onClick = cancel) { Text("Cancel") }
        Button(onClick = submit, enabled = name.isNotBlank()) { Text(if (profile == null) "Create" else "Save") }
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
}
