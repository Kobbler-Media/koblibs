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

// Design system (web-v2 look): pair with styles/base.css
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
export { longpress } from './utils/longpress';
export { ALPHABET, letterKeys, type LetterKey } from './utils/alphabet';
export { copyText } from './utils/clipboard';
export { toasts, type ToastItem } from './stores/toasts.svelte';
export type { Tone } from './components/tone';

// Settings building blocks (catalogue data stays with the app)
export { default as SettingRow } from './settings/SettingRow.svelte';
export { default as SectionCard } from './settings/SectionCard.svelte';
export { default as Switch } from './settings/Switch.svelte';
export { default as FieldControl } from './settings/FieldControl.svelte';
export { default as ActionRow } from './settings/ActionRow.svelte';
export { default as SettingsSearch } from './settings/SettingsSearch.svelte';
export { advanced } from './settings/advanced.svelte';
export { flash } from './settings/flash';
export { isShown, type FieldDef, type FieldKind, type SectionDef, type GroupDef } from './settings/catalog';
export { toDraft, fromDraft, buildPatch, fieldForError, humanizeError, type Draft, type Parsed, type PatchResult } from './settings/form';
export type { SettingsHit } from './settings/search';

// Stores
export {
  registerOverlay,
  unregisterOverlay,
  closeTopOverlay,
  hasOpenOverlays
} from './stores/overlay.svelte';

// Utils
export { createSseConnection, type SseConnection, type SseOptions, type SseConfig } from './utils/sse';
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
