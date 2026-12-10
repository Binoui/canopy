package dev.binoui.canopy

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.BrowserException
import uniffi.canopy_android.SearchEngine
import uniffi.canopy_android.SearchPreset
import uniffi.canopy_android.validateCustomSearchTemplate

internal data class SearchEngineDraftState(
    val customTemplate: String = "",
    val customExpanded: Boolean = false,
    val error: String? = null,
)

internal data class SearchEnginePresetChoice(
    val preset: SearchPreset,
    val label: String,
)

internal val SEARCH_ENGINE_PRESET_CHOICES: List<SearchEnginePresetChoice> = listOf(
    SearchEnginePresetChoice(SearchPreset.DUCK_DUCK_GO, "DuckDuckGo"),
    SearchEnginePresetChoice(SearchPreset.GOOGLE, "Google"),
    SearchEnginePresetChoice(SearchPreset.KAGI, "Kagi"),
    SearchEnginePresetChoice(SearchPreset.BRAVE, "Brave"),
    SearchEnginePresetChoice(SearchPreset.STARTPAGE, "Startpage"),
)

internal fun initialSearchEngineDraft(selected: SearchEngine): SearchEngineDraftState = when (selected) {
    is SearchEngine.Preset -> SearchEngineDraftState()
    is SearchEngine.Custom -> SearchEngineDraftState(
        customTemplate = selected.template,
        customExpanded = true,
        error = null,
    )
}

internal fun selectPresetDraft(state: SearchEngineDraftState): SearchEngineDraftState =
    state.copy(customExpanded = false, error = null)

internal fun expandCustomDraft(state: SearchEngineDraftState): SearchEngineDraftState =
    state.copy(customExpanded = true, error = null)

internal fun editCustomDraft(state: SearchEngineDraftState, value: String): SearchEngineDraftState =
    state.copy(customTemplate = value, customExpanded = true, error = null)

internal data class CustomSearchSubmit(
    val nextState: SearchEngineDraftState,
    val savedEngine: SearchEngine.Custom?,
)

internal fun submitCustomSearchDraft(
    state: SearchEngineDraftState,
    validate: (String) -> Result<String>,
): CustomSearchSubmit {
    val result = validate(state.customTemplate)
    return result.fold(
        onSuccess = { normalized ->
            CustomSearchSubmit(
                nextState = SearchEngineDraftState(
                    customTemplate = normalized,
                    customExpanded = true,
                    error = null,
                ),
                savedEngine = SearchEngine.Custom(normalized),
            )
        },
        onFailure = { failure ->
            CustomSearchSubmit(
                nextState = state.copy(
                    customExpanded = true,
                    error = failure.message ?: "Enter an https:// search URL template containing %s.",
                ),
                savedEngine = null,
            )
        },
    )
}

internal fun defaultValidateCustomTemplate(raw: String): Result<String> = try {
    Result.success(validateCustomSearchTemplate(raw))
} catch (error: BrowserException) {
    Result.failure(error)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SearchEngineSettingsSection(
    selected: SearchEngine,
    onSelect: (SearchEngine) -> Unit,
    validateCustom: (String) -> Result<String> = ::defaultValidateCustomTemplate,
) {
    val colors = MaterialTheme.colorScheme
    var draft by remember { mutableStateOf(initialSearchEngineDraft(selected)) }
    LaunchedEffect(selected) {
        draft = initialSearchEngineDraft(selected)
    }

    val isCustomSelected = selected is SearchEngine.Custom || draft.customExpanded

    Text(
        "Search engine",
        style = MaterialTheme.typography.titleSmall,
        color = colors.onSurfaceVariant,
        modifier = Modifier.padding(top = 4.dp, start = 4.dp, end = 4.dp),
    )
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                SEARCH_ENGINE_PRESET_CHOICES.forEach { choice ->
                    val active = !draft.customExpanded && selected == SearchEngine.Preset(choice.preset)
                    FilterChip(
                        selected = active,
                        onClick = {
                            draft = selectPresetDraft(draft)
                            onSelect(SearchEngine.Preset(choice.preset))
                        },
                        label = { Text(choice.label, maxLines = 1, softWrap = false) },
                    )
                }
                FilterChip(
                    selected = isCustomSelected,
                    onClick = { draft = expandCustomDraft(draft) },
                    label = { Text("Custom", maxLines = 1, softWrap = false) },
                )
            }

            if (isCustomSelected) {
                val saveCustom: () -> Unit = {
                    val outcome = submitCustomSearchDraft(draft, validateCustom)
                    draft = outcome.nextState
                    outcome.savedEngine?.let(onSelect)
                }
                OutlinedTextField(
                    value = draft.customTemplate,
                    onValueChange = { draft = editCustomDraft(draft, it) },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    isError = draft.error != null,
                    label = { Text("Custom URL template") },
                    placeholder = { Text("https://example.com/search?q=%s") },
                    supportingText = {
                        Text(draft.error ?: "Use https:// and %s where the search query goes.")
                    },
                    keyboardOptions = KeyboardOptions(
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Done,
                    ),
                    keyboardActions = KeyboardActions(onDone = { saveCustom() }),
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Button(onClick = saveCustom) {
                        Text("Save")
                    }
                }
            }
        }
    }
}
