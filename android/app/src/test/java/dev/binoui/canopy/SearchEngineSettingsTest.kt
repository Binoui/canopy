package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.SearchEngine
import uniffi.canopy_android.SearchPreset

class SearchEngineSettingsTest {
    @Test
    fun chipSelectionFollowsCommittedEngineOnly() {
        val committedKagi = SearchEngine.Preset(SearchPreset.KAGI)
        var draft = initialSearchEngineDraft(committedKagi)

        assertTrue(isPresetChipSelected(committedKagi, SearchPreset.KAGI))
        assertFalse(isPresetChipSelected(committedKagi, SearchPreset.DUCK_DUCK_GO))
        assertFalse(isCustomChipSelected(committedKagi))
        assertFalse(isCustomEditorVisible(committedKagi, draft))

        draft = expandCustomDraft(draft)
        assertTrue(isPresetChipSelected(committedKagi, SearchPreset.KAGI))
        assertFalse(isCustomChipSelected(committedKagi))
        assertTrue(isCustomEditorVisible(committedKagi, draft))

        draft = editCustomDraft(draft, "http://insecure.example/?q=%s")
        val failed = submitCustomSearchDraft(draft) {
            Result.failure(IllegalArgumentException("Search URL template must start with https://."))
        }
        assertNull(failed.savedEngine)
        assertTrue(isPresetChipSelected(committedKagi, SearchPreset.KAGI))
        assertFalse(isCustomChipSelected(committedKagi))
        assertTrue(isCustomEditorVisible(committedKagi, failed.nextState))

        val validDraft = editCustomDraft(failed.nextState, "https://search.example.org/?q=%s")
        val succeeded = submitCustomSearchDraft(validDraft) { raw -> Result.success(raw.trim()) }
        val committedCustom = succeeded.savedEngine!!
        assertFalse(isPresetChipSelected(committedCustom, SearchPreset.KAGI))
        assertTrue(isCustomChipSelected(committedCustom))
        assertTrue(isCustomEditorVisible(committedCustom, succeeded.nextState))
    }

    @Test
    fun initialDraftReflectsPresetOrCustomEngine() {
        val presetDraft = initialSearchEngineDraft(SearchEngine.Preset(SearchPreset.KAGI))
        assertFalse(presetDraft.customExpanded)
        assertEquals("", presetDraft.customTemplate)
        assertNull(presetDraft.error)

        val customDraft = initialSearchEngineDraft(
            SearchEngine.Custom("https://search.example.org/?q=%s"),
        )
        assertTrue(customDraft.customExpanded)
        assertEquals("https://search.example.org/?q=%s", customDraft.customTemplate)
        assertNull(customDraft.error)
    }

    @Test
    fun customSubmitShowsValidationErrorAndClearsOnEditOrPresetSwitch() {
        val expanded = expandCustomDraft(SearchEngineDraftState())
        assertTrue(expanded.customExpanded)

        val edited = editCustomDraft(expanded, "http://insecure.example/?q=%s")
        val failed = submitCustomSearchDraft(edited) {
            Result.failure(IllegalArgumentException("Search URL template must start with https://."))
        }
        assertNull(failed.savedEngine)
        assertEquals("Search URL template must start with https://.", failed.nextState.error)
        assertTrue(failed.nextState.customExpanded)

        val clearedByEdit = editCustomDraft(failed.nextState, "https://search.example.org/?q=%s")
        assertNull(clearedByEdit.error)

        val succeeded = submitCustomSearchDraft(clearedByEdit) { raw -> Result.success(raw.trim()) }
        assertEquals(SearchEngine.Custom("https://search.example.org/?q=%s"), succeeded.savedEngine)
        assertNull(succeeded.nextState.error)

        val backToPreset = selectPresetDraft(failed.nextState)
        assertFalse(backToPreset.customExpanded)
        assertNull(backToPreset.error)
    }
}
