package dev.canopy

import android.net.Uri
import android.view.View
import android.widget.FrameLayout
import androidx.activity.compose.BackHandler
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.launch
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.ChromeEffect
import uniffi.canopy_android.LinkOffer
import uniffi.canopy_android.PageId
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status

private val CanopyGreen = Color(0xFF2F9E5F)
private val LightColors = lightColorScheme(
    primary = Color(0xFF176B3E),
    primaryContainer = Color(0xFFD8F4E3),
    onPrimaryContainer = Color(0xFF103C27),
    surface = Color(0xFFF9FBF9),
    surfaceContainerLow = Color(0xFFEFF4F0),
    surfaceContainerHigh = Color(0xFFE5EEE8),
)
private val DarkColors = darkColorScheme(
    primary = Color(0xFF76DA9E),
    primaryContainer = Color(0xFF153C29),
    onPrimaryContainer = Color(0xFFCBF8DC),
    surface = Color(0xFF161A17),
    surfaceContainerLow = Color(0xFF1E2520),
    surfaceContainerHigh = Color(0xFF29352D),
)

private sealed interface ChromeSheet {
    data class Address(val url: String, val newTreeOnly: Boolean = false) : ChromeSheet
    data class Link(val offer: LinkOffer) : ChromeSheet
}

internal fun dispatchBack(sheetOpen: Boolean, dismissSheet: () -> Unit, back: () -> Unit) {
    if (sheetOpen) dismissSheet() else back()
}

@Composable
internal fun CanopyScreen(browser: BrowserController, pages: FrameLayout) {
    val frame by browser.frame.collectAsState()
    val error by browser.error.collectAsState()
    val trees by browser.trees.collectAsState()
    val showing = frame?.showing
    var islands by rememberSaveable { mutableStateOf(false) }
    var sheet by remember { mutableStateOf<ChromeSheet?>(null) }
    val snackbar = remember { SnackbarHostState() }
    val dismiss = { sheet = null }

    BackHandler(enabled = sheet != null || (!islands && showing != null)) {
        dispatchBack(sheet != null, dismiss, browser::back)
    }

    LaunchedEffect(islands, frame?.revision) {
        if (islands) browser.readTrees()
    }

    LaunchedEffect(browser) {
        browser.chrome.collect { effect ->
            when (effect) {
                is ChromeEffect.LinkSheet -> {
                    if (!islands && sheet == null) sheet = ChromeSheet.Link(effect.offer)
                }
                is ChromeEffect.Queued -> {
                    snackbar.currentSnackbarData?.dismiss()
                    launch {
                        val result = snackbar.showSnackbar("Saved for later", "Undo", duration = SnackbarDuration.Long)
                        if (result == SnackbarResult.ActionPerformed) browser.send(BrowserInput.UndoLater(effect.page))
                    }
                }
                ChromeEffect.LaterRefused -> {
                    snackbar.currentSnackbarData?.dismiss()
                    launch { snackbar.showSnackbar("The page changed. Link wasn’t saved.") }
                }
                ChromeEffect.ShowIslands -> islands = true
            }
        }
    }

    LaunchedEffect(error) {
        error?.takeIf { frame != null }?.let {
            snackbar.showSnackbar(it)
            browser.clearError()
        }
    }

    MaterialTheme(colorScheme = if (isSystemInDarkTheme()) DarkColors else LightColors) {
        Surface(modifier = Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().safeDrawingPadding()) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    AndroidView(
                        factory = { pages },
                        modifier = Modifier.fillMaxSize(),
                        update = { it.visibility = if (islands) View.INVISIBLE else View.VISIBLE },
                    )
                    when {
                        islands -> TreesScreen(
                            trees = trees,
                            open = {
                                islands = false
                                browser.send(BrowserInput.OpenTree(it))
                            },
                            newTree = { sheet = ChromeSheet.Address("", newTreeOnly = true) },
                        )
                        frame == null -> {
                            if (error == null) {
                                CircularProgressIndicator(Modifier.align(Alignment.Center), color = CanopyGreen)
                            } else {
                                Text(error.orEmpty(), Modifier.align(Alignment.Center).padding(24.dp))
                            }
                        }
                        showing == null -> StartScreen { browser.send(BrowserInput.Address(it, AddressScope.NEW_TREE)) }
                    }
                    SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter))
                }
                if (!islands && showing != null) {
                    BrowserBar(
                        showing,
                        edit = {
                            val url = when (val status = showing.status) {
                                is Status.Loading -> status.url
                                is Status.Failed -> status.url
                                Status.Ready -> showing.page?.url.orEmpty()
                            }
                            sheet = ChromeSheet.Address(url)
                        },
                        openNext = { browser.send(BrowserInput.Next(it)) },
                    )
                }
            }
        }

        when (val openSheet = sheet) {
            is ChromeSheet.Address -> AddressSheet(openSheet.url, openSheet.newTreeOnly, dismiss) { text, scope ->
                dismiss()
                islands = false
                browser.send(BrowserInput.Address(text, scope))
            }
            is ChromeSheet.Link -> LinkSheet(openSheet.offer, dismiss) {
                browser.send(BrowserInput.ChooseLink(openSheet.offer.id, it))
            }
            null -> Unit
        }
    }
}

@Composable
private fun StartScreen(open: (String) -> Unit) {
    var address by rememberSaveable { mutableStateOf("") }
    val keyboard = LocalSoftwareKeyboardController.current
    val submit = {
        if (address.isNotBlank()) {
            keyboard?.hide()
            open(address)
        }
    }

    Box(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            Modifier.widthIn(max = 480.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text("Canopy", style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
            Text("Start a tree", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary)
            OutlinedTextField(
                value = address,
                onValueChange = { address = it },
                modifier = Modifier.fillMaxWidth(),
                label = { Text("Search or type a web address") },
                singleLine = true,
                keyboardOptions = addressKeyboard,
                keyboardActions = KeyboardActions(onGo = { submit() }),
                shape = RoundedCornerShape(18.dp),
            )
            Button(onClick = submit, enabled = address.isNotBlank(), modifier = Modifier.align(Alignment.End)) {
                Text("Go")
            }
        }
    }
}

@Composable
private fun BrowserBar(showing: Showing, edit: () -> Unit, openNext: (PageId) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val page = showing.page
    val host = when (val status = showing.status) {
        is Status.Loading -> Uri.parse(status.url).host ?: status.url
        is Status.Failed -> Uri.parse(status.url).host ?: status.url
        Status.Ready -> page?.site.orEmpty()
    }
    val title = when (showing.status) {
        is Status.Failed -> "Could not load"
        is Status.Loading -> host
        Status.Ready -> page?.name?.ifBlank { host } ?: "Search or type a web address"
    }

    Column(Modifier.fillMaxWidth()) {
        if (showing.status is Status.Loading) {
            LinearProgressIndicator(Modifier.fillMaxWidth(), color = CanopyGreen)
        }
        Surface(color = colors.surfaceContainerLow) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                showing.tree?.let { tree ->
                    Surface(
                        Modifier.size(48.dp).semantics { contentDescription = "Tree: ${tree.name}" },
                        color = colors.primaryContainer,
                        contentColor = colors.onPrimaryContainer,
                        shape = RoundedCornerShape(14.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Text(tree.site.take(1).uppercase(), fontWeight = FontWeight.Bold)
                        }
                    }
                }
                Surface(
                    onClick = edit,
                    modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                    color = colors.surfaceContainerHigh,
                    shape = RoundedCornerShape(18.dp),
                ) {
                    Column(Modifier.padding(horizontal = 14.dp, vertical = 5.dp), verticalArrangement = Arrangement.Center) {
                        Text(title, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (host.isNotEmpty() && host != title) {
                            Text(host, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
                showing.next?.let { next ->
                    Surface(
                        onClick = { openNext(next.page.id) },
                        modifier = Modifier.widthIn(max = 152.dp).heightIn(min = 48.dp),
                        color = colors.primaryContainer,
                        contentColor = colors.onPrimaryContainer,
                        shape = RoundedCornerShape(18.dp),
                    ) {
                        Row(
                            Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                            horizontalArrangement = Arrangement.spacedBy(7.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            SiteLetter(next.page.site, Modifier.size(28.dp))
                            Column {
                                Text("Next · ${next.waiting}", style = MaterialTheme.typography.titleSmall)
                                Text(
                                    next.page.name.ifBlank { next.page.site },
                                    style = MaterialTheme.typography.bodySmall,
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AddressSheet(url: String, newTreeOnly: Boolean, dismiss: () -> Unit, open: (String, AddressScope) -> Unit) {
    var address by rememberSaveable(stateSaver = TextFieldValue.Saver) {
        mutableStateOf(TextFieldValue(url, TextRange(0, url.length)))
    }
    var scope by rememberSaveable {
        mutableStateOf(if (newTreeOnly) AddressScope.NEW_TREE else AddressScope.THIS_TREE)
    }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val submit = {
        if (address.text.isNotBlank()) {
            keyboard?.hide()
            open(address.text, scope)
        }
    }

    ModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            OutlinedTextField(
                value = address,
                onValueChange = { address = it },
                modifier = Modifier.fillMaxWidth().focusRequester(focus),
                label = { Text("Search or type a web address") },
                singleLine = true,
                keyboardOptions = addressKeyboard,
                keyboardActions = KeyboardActions(onGo = { submit() }),
                shape = RoundedCornerShape(18.dp),
            )
            if (!newTreeOnly) {
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    SegmentedButton(
                        selected = scope == AddressScope.THIS_TREE,
                        onClick = { scope = AddressScope.THIS_TREE },
                        shape = SegmentedButtonDefaults.itemShape(index = 0, count = 2),
                        label = { Text("In this tree") },
                    )
                    SegmentedButton(
                        selected = scope == AddressScope.NEW_TREE,
                        onClick = { scope = AddressScope.NEW_TREE },
                        shape = SegmentedButtonDefaults.itemShape(index = 1, count = 2),
                        label = { Text("New tree") },
                    )
                }
            }
            Button(onClick = submit, enabled = address.text.isNotBlank(), modifier = Modifier.align(Alignment.End)) {
                Text("Go")
            }
        }
        LaunchedEffect(Unit) { focus.requestFocus() }
    }
}

private val addressKeyboard = KeyboardOptions(
    autoCorrectEnabled = false,
    keyboardType = KeyboardType.Uri,
    imeAction = ImeAction.Go,
)
