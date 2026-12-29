// Components
export { default as InfiniteScroll } from './components/InfiniteScroll.svelte';
export { default as ScrollToTop } from './components/ScrollToTop.svelte';
export { default as Toast } from './components/Toast.svelte';
export { default as Modal } from './components/Modal.svelte';
export { default as MultiSelectBar } from './components/MultiSelectBar.svelte';
export { default as ExpandableSidebar } from './components/ExpandableSidebar.svelte';
export { default as DeleteConfirmModal } from './components/DeleteConfirmModal.svelte';
export { default as SearchSelect } from './components/SearchSelect.svelte';
export { default as MultiSearchSelect } from './components/MultiSearchSelect.svelte';
export { default as WaveformTrim } from './components/WaveformTrim.svelte';
export { default as FaTranscript } from './components/FaTranscript.svelte';

// Design system (the kobbler look): pair with styles/base.css
export { default as Menu } from './components/Menu.svelte';
export { default as Tabs } from './components/Tabs.svelte';
export { default as Confirm } from './components/Confirm.svelte';
export { default as ActionSheet } from './components/ActionSheet.svelte';
export { default as BulkBar } from './components/BulkBar.svelte';
export { default as EmptyState } from './components/EmptyState.svelte';
export { default as Toaster } from './components/Toaster.svelte';
export { default as StatusPill } from './components/StatusPill.svelte';
export { default as ManageCard } from './components/ManageCard.svelte';
export { default as EditorSheet } from './components/EditorSheet.svelte';
export { default as Avatar } from './components/Avatar.svelte';
export { default as AlphaBar } from './components/AlphaBar.svelte';
export { default as Splash } from './components/Splash.svelte';
export { default as AreaChart } from './components/AreaChart.svelte';
export { default as Sparkline } from './components/Sparkline.svelte';
export { default as BarChart, type Bar } from './components/BarChart.svelte';
export { default as StoryTimeline } from './components/StoryTimeline.svelte';
export { default as StoryStep } from './components/StoryStep.svelte';
export { default as ScoreBar } from './components/ScoreBar.svelte';
export { default as CheckList, type Check, type CheckState } from './components/CheckList.svelte';
export { default as ProviderGrid, type Provider } from './components/ProviderGrid.svelte';
export { default as ProviderTile } from './components/ProviderTile.svelte';
export { default as IconTile } from './components/IconTile.svelte';
export { default as StatTile } from './components/StatTile.svelte';
export { default as ReleaseName } from './components/ReleaseName.svelte';
export { default as TagInput } from './components/TagInput.svelte';
export { default as ChipSelect } from './components/ChipSelect.svelte';
export { default as Segmented } from './components/Segmented.svelte';
export { default as SecretInput } from './components/SecretInput.svelte';
export { default as UsageMeter } from './components/UsageMeter.svelte';
export { usageFraction, usageTone } from './utils/usage';
export { default as FolderBrowser, type FolderListing } from './components/FolderBrowser.svelte';
export { chartPoints, linePath, areaPath, barFractions, peak, type Point } from './utils/chart';
export { clampScore, scoreTone } from './utils/score';
export { splitRelease, type ReleaseSpan } from './utils/release-spans';
export { addTags, removeTag, toggleValue } from './utils/tags';
export { moveIndex } from './utils/roving';
export { pathCrumbs, folderName, type Crumb } from './utils/path';
export { longpress } from './utils/longpress';
export { ALPHABET, letterKeys, letterOf, type LetterKey } from './utils/alphabet';
export { copyText } from './utils/clipboard';
export { errorText, GENERIC_ERROR } from './utils/error-text';
export { toasts, type ToastItem } from './stores/toasts.svelte';
export { toneColor, type Tone, type Accent } from './components/tone';

// Settings building blocks (catalogue data stays with the app)
export { default as SettingRow } from './settings/SettingRow.svelte';
export { default as SectionCard } from './settings/SectionCard.svelte';
export { default as Switch } from './settings/Switch.svelte';
export { default as FieldControl } from './settings/FieldControl.svelte';
export { default as ActionRow } from './settings/ActionRow.svelte';
export { default as AdvancedBlock } from './settings/AdvancedBlock.svelte';
export { default as SettingsSearch } from './settings/SettingsSearch.svelte';
export { advanced } from './settings/advanced.svelte';
export { flash } from './settings/flash';
export {
	inUse,
	isShown,
	type FieldDef,
	type FieldKind,
	type SectionDef,
	type GroupDef
} from './settings/catalog';
export {
	toDraft,
	fromDraft,
	buildPatch,
	fieldForError,
	humanizeError,
	type Draft,
	type Parsed,
	type PatchResult
} from './settings/form';
export type { SettingsHit } from './settings/search';

// Stores
export {
	registerOverlay,
	unregisterOverlay,
	closeTopOverlay,
	hasOpenOverlays
} from './stores/overlay.svelte';

// Utils
export {
	createSseConnection,
	type SseConnection,
	type SseOptions,
	type SseConfig
} from './utils/sse';
export { formatAge, formatDate, formatBytes } from './utils/format';
export { createDebouncedSseHandler } from './utils/sse-debounce';
export { uid } from './utils/uid';
export {
	encodeWavMono16,
	encodeWav16,
	fileListWith,
	blobToMonoSamples,
	blobToChannels,
	downmixMono,
	sliceSamples,
	waveformPeaks,
	detectBestWindow,
	snapToSilence,
	formatSamplesAsTime
} from './utils/audio';
export { parseTtsSse, type ParseTtsSseOptions } from './utils/tts-sse';
export { parseKobblerNdjson, type ParseKobblerNdjsonOptions } from './utils/kobbler-ndjson';
export {
	createFaPlayback,
	type FaEvent,
	type FaPlayback,
	type FaPlaybackState,
	type FaWord,
	type FaTimings,
	type CreateFaPlaybackOptions
} from './utils/fa-playback.svelte';

// Re-export types
export type { OverlayEntry } from './stores/overlay.svelte';
export type { SearchSelectItem, MultiSearchSelectItem } from './components/search-select-types';
