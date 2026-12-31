use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::media::MediaWant;

/// Request to search for streamable content via debrid providers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamSearchRequest {
    /// Structured media want (title, year, identifiers, etc.).
    #[serde(default)]
    pub media_want: Option<MediaWant>,
    /// Free-text search query (used if media_want is not provided).
    #[serde(default)]
    pub query: String,
    /// Media type filter (e.g., "movie", "tv").
    #[serde(default)]
    pub media_type: Option<String>,
    /// Quality profile to score against.
    #[serde(default)]
    pub quality_profile_id: Option<Uuid>,
    /// Maximum number of results to return.
    #[serde(default)]
    pub limit: Option<u32>,
    /// Whether to include uncached results (default: false).
    #[serde(default)]
    pub include_uncached: Option<bool>,
    /// A release the caller already played for this title, or for the previous episode of
    /// the same show. Ranking favours the same pack, then the same binge group, then the
    /// same release group, within each availability tier.
    #[serde(default)]
    pub prefer: Option<StreamPreference>,
    /// Preferred audio languages, most preferred first: English names ("italian") or
    /// ISO 639-1/639-2 codes.
    #[serde(default)]
    pub audio_languages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPreference {
    pub release_key: String,
    #[serde(default)]
    pub file_id: Option<i32>,
    #[serde(default)]
    pub release_title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamAvailability {
    Ready,
    Likely,
    Unknown,
    Uncached,
}

/// The section of the stream list an option belongs to, in list order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamGroup {
    Played,
    Account,
    Available,
    Uncached,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamPlayback {
    Worked,
    Failed,
}

/// Source type of a stream option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamSourceType {
    Torrent,
    Usenet,
}

/// Identifies an NZB by the indexer that listed it. Only kobload can turn it into a download
/// URL, so indexer API keys never leave kobload.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NzbRef {
    pub indexer_id: String,
    pub guid: String,
}

/// A file within a streamable torrent/NZB.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamFile {
    /// Provider-specific file ID.
    pub id: i32,
    /// File path within the torrent/archive.
    pub path: String,
    /// File size in bytes.
    pub size: i64,
}

/// A single streamable option returned from stream search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamOption {
    /// Unique ID for this result (used in resolve requests).
    pub id: String,
    /// Raw release title from the indexer.
    pub release_title: String,
    /// Total file size in bytes.
    pub size: i64,
    /// Indexer that provided this release.
    pub indexer: String,
    /// The release's identity: a torrent's info hash, or `nzb-<sha256>` for an imported NZB.
    /// `None` for an NZB not yet imported.
    #[serde(default)]
    pub release_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nzb_ref: Option<NzbRef>,
    /// Magnet URL for the torrent.
    #[serde(default)]
    pub magnet_url: Option<String>,
    /// Parsed quality information.
    #[serde(default)]
    pub quality: Option<serde_json::Value>,
    /// Overall score (want scoring + debrid boost).
    pub total_score: f64,
    /// Match score component (title/year/identifiers).
    pub match_score: f64,
    /// Quality score component (resolution/codec/audio).
    pub quality_score: f64,
    /// Which debrid provider has this cached.
    pub debrid_provider: String,
    /// Debrid provider ID for resolve requests.
    pub debrid_provider_id: Uuid,
    /// Whether this is instantly available (cached) on the debrid provider.
    pub cached: bool,
    /// Torrent or Usenet source.
    pub source_type: StreamSourceType,
    /// Files within this release.
    #[serde(default)]
    pub files: Vec<StreamFile>,
    /// When this release was published.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// Torrentio's `behaviorHints.bingeGroup`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binge_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback: Option<StreamPlayback>,
    /// A viewer marked this copy as bad. It reads as `playback: failed` until withdrawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reported_bad: bool,
    /// `ready`: we resolved it on this account recently. `likely`: a third party reports it
    /// cached. `uncached`: it would have to download first. `cached` is `availability == ready`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability: Option<StreamAvailability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<StreamGroup>,
    /// Audio languages the release name lists, in its order, as ISO 639-1 codes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_languages: Vec<String>,
    /// Seeders as a tracker or the site itself gave them for this search. `None` when neither
    /// was asked: the count a release was indexed with is not passed on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seeders: Option<u32>,
    /// The `id` of the higher-ranked option that is the same release from another listing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_of: Option<String>,
}

/// Response from stream search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamSearchResponse {
    /// Ranked stream options, #1 = auto-play pick.
    pub options: Vec<StreamOption>,
    /// Non-fatal errors encountered during search (e.g., one indexer timed out).
    #[serde(default)]
    pub errors: Vec<String>,
}

/// What happened when a client played (or failed to play) a resolved release.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamOutcomeReport {
    /// Falls back to the first enabled provider when absent.
    #[serde(default)]
    pub debrid_provider_id: Option<Uuid>,
    pub release_key: String,
    #[serde(default)]
    pub file_id: Option<i32>,
    pub ok: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub release_title: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
}

/// Request to resolve a stream option into a playable URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamResolveRequest {
    /// Which debrid provider to use.
    pub debrid_provider_id: Uuid,
    #[serde(default)]
    pub release_key: Option<String>,
    /// Magnet URL (for torrent sources).
    #[serde(default)]
    pub magnet_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nzb_ref: Option<NzbRef>,
    /// Specific file to stream (for multi-file torrents).
    #[serde(default)]
    pub file_id: Option<i32>,
    /// `warm` resolves ahead of a tap and yields to `user` resolves. Absent means `user`.
    #[serde(default)]
    pub priority: Option<StreamPriority>,
    /// The episode or film being played; a pack's hash only has a title for the whole pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// The episode being played, so a pack resolves to that episode's file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episode: Option<StreamEpisode>,
    /// Listed length of the episode or film. Kobload refuses a file far shorter than it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_minutes: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamEpisode {
    pub season: i32,
    pub episode: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamPriority {
    #[default]
    User,
    Warm,
}

/// Response with a resolved direct stream URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamResolveResponse {
    /// Direct HTTP URL for streaming (supports Range requests).
    pub stream_url: String,
    /// Filename of the stream.
    pub filename: String,
    /// File size in bytes.
    pub filesize: i64,
    /// MIME type if known.
    #[serde(default)]
    pub mime_type: Option<String>,
    /// When this URL expires (ISO 8601).
    #[serde(default)]
    pub expires_at: Option<String>,
    /// Whether the content was already cached on the debrid provider.
    /// When false, the provider is downloading the torrent/NZB and the URL
    /// may not be immediately streamable until the download completes.
    #[serde(default = "default_cached")]
    pub cached: bool,
    /// Provider-side torrent/download ID (useful for status polling when uncached).
    #[serde(default)]
    pub torrent_id: Option<String>,
    /// The release's identity once known; an NZB only gets one when it is imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_key: Option<String>,
    /// A second URL to the same bytes for background cache-ahead, served below playback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_url: Option<String>,
    /// The file within the release that was resolved, when the release holds several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<i32>,
}

fn default_cached() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_is_lowercase_and_optional() {
        for (value, json) in [
            (StreamAvailability::Ready, "\"ready\""),
            (StreamAvailability::Likely, "\"likely\""),
            (StreamAvailability::Unknown, "\"unknown\""),
            (StreamAvailability::Uncached, "\"uncached\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), json);
        }
        let option: StreamOption = serde_json::from_value(serde_json::json!({
            "id": "x", "release_title": "t", "size": 1, "indexer": "i", "total_score": 0.0,
            "match_score": 0.0, "quality_score": 0.0, "debrid_provider": "real_debrid",
            "debrid_provider_id": Uuid::nil(), "cached": false, "source_type": "torrent"
        }))
        .unwrap();
        assert_eq!(option.availability, None);
        assert_eq!(option.group, None);
        assert!(
            !serde_json::to_string(&option)
                .unwrap()
                .contains("availability")
        );
        for (value, json) in [
            (StreamGroup::Played, "\"played\""),
            (StreamGroup::Account, "\"account\""),
            (StreamGroup::Available, "\"available\""),
            (StreamGroup::Uncached, "\"uncached\""),
            (StreamGroup::Failed, "\"failed\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), json);
        }
        assert!(option.audio_languages.is_empty());
    }

    #[test]
    fn usenet_options_carry_an_nzb_ref_and_never_a_url() {
        let option: crate::StreamOption = serde_json::from_value(serde_json::json!({
            "id": "x", "release_title": "t", "size": 1, "indexer": "i", "total_score": 0.0,
            "match_score": 0.0, "quality_score": 0.0, "debrid_provider": "usenet",
            "debrid_provider_id": Uuid::nil(), "cached": true, "source_type": "usenet",
            "nzb_ref": { "indexer_id": "7", "guid": "g" }
        }))
        .unwrap();
        assert_eq!(
            option.nzb_ref,
            Some(crate::NzbRef {
                indexer_id: "7".into(),
                guid: "g".into()
            })
        );
        assert_eq!(option.release_key, None);
        let json = serde_json::to_string(&option).unwrap();
        assert!(!json.contains("nzb_url") && !json.contains("info_hash"));
        let resolved: StreamResolveResponse = serde_json::from_value(serde_json::json!({
            "stream_url": "u", "filename": "f", "filesize": 1,
            "release_key": "nzb-ab", "cache_url": "c"
        }))
        .unwrap();
        assert_eq!(resolved.release_key.as_deref(), Some("nzb-ab"));
        assert_eq!(resolved.cache_url.as_deref(), Some("c"));
        assert_eq!(resolved.file_id, None);
        let request: StreamResolveRequest = serde_json::from_value(serde_json::json!({
            "debrid_provider_id": Uuid::nil(), "episode": { "season": 1, "episode": 5 }
        }))
        .unwrap();
        assert_eq!(
            request.episode,
            Some(crate::StreamEpisode {
                season: 1,
                episode: 5
            })
        );
    }

    #[test]
    fn new_request_fields_default_when_absent() {
        let search: StreamSearchRequest = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(search.audio_languages.is_empty());
        let resolve: StreamResolveRequest =
            serde_json::from_value(serde_json::json!({ "debrid_provider_id": Uuid::nil() }))
                .unwrap();
        assert_eq!(resolve.priority, None);
        assert_eq!(resolve.priority.unwrap_or_default(), StreamPriority::User);
        let warm: StreamResolveRequest = serde_json::from_value(
            serde_json::json!({ "debrid_provider_id": Uuid::nil(), "priority": "warm" }),
        )
        .unwrap();
        assert_eq!(warm.priority, Some(StreamPriority::Warm));
    }
}
