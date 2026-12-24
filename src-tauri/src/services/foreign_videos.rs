//! Settings → Language & Region, "Videos from other countries": keeps recommendations (Home, Shorts,
//! the related lane and with it autoplay) to the viewer's own language and country. Channels the
//! viewer follows are always kept, and nothing the viewer asks for (search, a channel's page, a
//! playlist) is filtered.
//!
//! A title tells its language at once. A channel's country is on its About panel, two requests
//! away, so it is looked up once per channel and kept in `channel_countries`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use sqlx::SqlitePool;

use crate::api::innertube::core::locale;
use crate::db::channel_countries;
use crate::db::settings::get_setting;
use crate::flow_neuro::keyspec::languages;
use crate::services::home_feed::inputs::subscriptions;
use crate::services::youtube_service::YoutubeService;

const SETTING_KEY: &str = "foreign_videos";
const LOOKUP_CONCURRENCY: usize = 4;
/// Two requests each, so a long list never floods the site.
const LOOKUPS_PER_LIST: usize = 40;
/// How long a list waits for its channels' countries. Lookups still running then finish in the
/// background, so the next list knows them.
const LOOKUP_BUDGET: Duration = Duration::from_secs(3);

/// English names of the countries the region setting offers (`src/lib/regionOptions.ts`; a test
/// keeps the two equal), as a channel's About panel writes them.
const COUNTRY_NAMES: [(&str, &str); 107] = [
    ("DZ", "Algeria"),
    ("AR", "Argentina"),
    ("AU", "Australia"),
    ("AT", "Austria"),
    ("AZ", "Azerbaijan"),
    ("BH", "Bahrain"),
    ("BD", "Bangladesh"),
    ("BY", "Belarus"),
    ("BE", "Belgium"),
    ("BO", "Bolivia"),
    ("BA", "Bosnia and Herzegovina"),
    ("BR", "Brazil"),
    ("BG", "Bulgaria"),
    ("CA", "Canada"),
    ("CL", "Chile"),
    ("CO", "Colombia"),
    ("CR", "Costa Rica"),
    ("HR", "Croatia"),
    ("CY", "Cyprus"),
    ("CZ", "Czechia"),
    ("DK", "Denmark"),
    ("DO", "Dominican Republic"),
    ("EC", "Ecuador"),
    ("EG", "Egypt"),
    ("SV", "El Salvador"),
    ("EE", "Estonia"),
    ("FI", "Finland"),
    ("FR", "France"),
    ("GE", "Georgia"),
    ("DE", "Germany"),
    ("GH", "Ghana"),
    ("GR", "Greece"),
    ("GT", "Guatemala"),
    ("HN", "Honduras"),
    ("HK", "Hong Kong"),
    ("HU", "Hungary"),
    ("IS", "Iceland"),
    ("IN", "India"),
    ("ID", "Indonesia"),
    ("IQ", "Iraq"),
    ("IE", "Ireland"),
    ("IL", "Israel"),
    ("IT", "Italy"),
    ("JM", "Jamaica"),
    ("JP", "Japan"),
    ("JO", "Jordan"),
    ("KZ", "Kazakhstan"),
    ("KE", "Kenya"),
    ("KW", "Kuwait"),
    ("LV", "Latvia"),
    ("LB", "Lebanon"),
    ("LY", "Libya"),
    ("LI", "Liechtenstein"),
    ("LT", "Lithuania"),
    ("LU", "Luxembourg"),
    ("MY", "Malaysia"),
    ("MT", "Malta"),
    ("MX", "Mexico"),
    ("ME", "Montenegro"),
    ("MA", "Morocco"),
    ("NP", "Nepal"),
    ("NL", "Netherlands"),
    ("NZ", "New Zealand"),
    ("NI", "Nicaragua"),
    ("NG", "Nigeria"),
    ("MK", "North Macedonia"),
    ("NO", "Norway"),
    ("OM", "Oman"),
    ("PK", "Pakistan"),
    ("PA", "Panama"),
    ("PG", "Papua New Guinea"),
    ("PY", "Paraguay"),
    ("PE", "Peru"),
    ("PH", "Philippines"),
    ("PL", "Poland"),
    ("PT", "Portugal"),
    ("PR", "Puerto Rico"),
    ("QA", "Qatar"),
    ("RO", "Romania"),
    ("RU", "Russia"),
    ("SA", "Saudi Arabia"),
    ("SN", "Senegal"),
    ("RS", "Serbia"),
    ("SG", "Singapore"),
    ("SK", "Slovakia"),
    ("SI", "Slovenia"),
    ("ZA", "South Africa"),
    ("KR", "South Korea"),
    ("ES", "Spain"),
    ("LK", "Sri Lanka"),
    ("SE", "Sweden"),
    ("CH", "Switzerland"),
    ("TW", "Taiwan"),
    ("TZ", "Tanzania"),
    ("TH", "Thailand"),
    ("TN", "Tunisia"),
    ("TR", "Turkey"),
    ("UG", "Uganda"),
    ("UA", "Ukraine"),
    ("AE", "United Arab Emirates"),
    ("GB", "United Kingdom"),
    ("US", "United States"),
    ("UY", "Uruguay"),
    ("VE", "Venezuela"),
    ("VN", "Vietnam"),
    ("YE", "Yemen"),
    ("ZW", "Zimbabwe"),
];

/// Languages written in the Latin alphabet need not be told apart to know that a title in another
/// script is foreign to them.
const NON_LATIN_LANGUAGES: [&str; 34] = [
    "am", "ar", "be", "bg", "bn", "el", "fa", "gu", "he", "hi", "hy", "iw", "ja", "ka", "kk", "km",
    "kn", "ko", "ky", "lo", "mk", "ml", "mn", "mr", "my", "ne", "pa", "ru", "si", "sr", "ta", "te",
    "th", "uk",
];
const OTHER_NON_LATIN_LANGUAGES: [&str; 2] = ["ur", "zh"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ForeignMode {
    Show,
    HideOtherLanguages,
    #[default]
    HideOtherCountries,
}

impl ForeignMode {
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("show") => Self::Show,
            Some("language") => Self::HideOtherLanguages,
            _ => Self::HideOtherCountries,
        }
    }

    pub async fn load(pool: &SqlitePool) -> Self {
        let value = get_setting(pool, SETTING_KEY).await.ok().flatten();
        Self::parse(value.as_deref())
    }
}

/// The choice a list was built under: a change to any part builds the list anew.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForeignChoice {
    mode: ForeignMode,
    language: String,
    country: String,
}

/// What decides whether a recommended video is foreign to the viewer.
#[derive(Debug, Clone, Default)]
pub struct ForeignFilter {
    choice: ForeignChoice,
    followed: HashSet<String>,
    /// Channels looked up so far and the country each named.
    countries: HashMap<String, Option<String>>,
}

/// Something recommended, as the filter reads it.
pub trait Recommended {
    fn title(&self) -> &str;
    fn channel(&self) -> &str;
}

impl Recommended for crate::models::video::VideoSummary {
    fn title(&self) -> &str {
        &self.title
    }
    fn channel(&self) -> &str {
        self.channel_id.as_deref().unwrap_or_default()
    }
}

impl Recommended for crate::services::home_feed::card::Card {
    fn title(&self) -> &str {
        &self.video.title
    }
    fn channel(&self) -> &str {
        self.channel_id()
    }
}

impl Recommended for crate::models::video::RelatedContentItem {
    fn title(&self) -> &str {
        &self.title
    }
    fn channel(&self) -> &str {
        self.channel_id.as_deref().unwrap_or_default()
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn country_name(code: &str) -> Option<&'static str> {
    COUNTRY_NAMES
        .iter()
        .find(|(known, _)| *known == code)
        .map(|(_, name)| *name)
}

/// Whether `title` is clearly written in another language than `home`. A title that could be
/// either, such as a name or two words, is not.
fn is_other_language(title: &str, home: &str) -> bool {
    let home = languages::normalize(home);
    let (latin, other) =
        title
            .chars()
            .filter(|c| c.is_alphabetic())
            .fold((0, 0), |(latin, other), c| {
                // Latin letters with their accents end at U+024F; Vietnamese adds U+1E00 to U+1EFF.
                if c <= '\u{24f}' || ('\u{1e00}'..='\u{1eff}').contains(&c) {
                    (latin + 1, other)
                } else {
                    (latin, other + 1)
                }
            });
    let home_is_latin = !NON_LATIN_LANGUAGES
        .iter()
        .chain(&OTHER_NON_LATIN_LANGUAGES)
        .any(|language| *language == home);
    if home_is_latin && other > 0 {
        // A few foreign words inside a title the viewer can read do not make it foreign.
        return other > latin;
    }
    languages::detect_text(title).is_some_and(|language| language != home)
}

impl ForeignFilter {
    pub async fn load(pool: &SqlitePool) -> Self {
        let choice = ForeignChoice {
            mode: ForeignMode::load(pool).await,
            language: locale::content_language(),
            country: locale::content_country(),
        };
        if choice.mode == ForeignMode::Show {
            return Self {
                choice,
                ..Self::default()
            };
        }
        let Ok(followed) = subscriptions(pool).await else {
            // Without the followed channels the filter could hide them, so it hides nothing.
            tracing::warn!("Followed channels could not be read; foreign videos are not hidden");
            return Self {
                choice: ForeignChoice {
                    mode: ForeignMode::Show,
                    ..choice
                },
                ..Self::default()
            };
        };
        Self {
            followed: followed.ids(),
            countries: channel_countries::all(pool, now_ms())
                .await
                .unwrap_or_default(),
            choice,
        }
    }

    #[must_use]
    pub fn choice(&self) -> &ForeignChoice {
        &self.choice
    }

    #[must_use]
    pub fn hides(&self, item: &impl Recommended) -> bool {
        self.hides_given(item, &self.countries)
    }

    fn hides_given(
        &self,
        item: &impl Recommended,
        countries: &HashMap<String, Option<String>>,
    ) -> bool {
        if self.choice.mode == ForeignMode::Show || self.followed.contains(item.channel()) {
            return false;
        }
        is_other_language(item.title(), &self.choice.language)
            || self.choice.mode == ForeignMode::HideOtherCountries
                && country_name(&self.choice.country).is_some_and(|home| {
                    countries
                        .get(item.channel())
                        .and_then(Option::as_deref)
                        .is_some_and(|country| country != home)
                })
    }

    /// Channels of `items` whose country is worth looking up: not followed, not known yet, and
    /// not already hidden by the language of the title.
    fn unknown_channels<T: Recommended>(&self, items: &[T]) -> Vec<String> {
        if self.choice.mode != ForeignMode::HideOtherCountries
            || country_name(&self.choice.country).is_none()
        {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        items
            .iter()
            .filter(|item| {
                let channel = item.channel();
                channel.starts_with("UC")
                    && !self.countries.contains_key(channel)
                    && !self.hides(*item)
                    && !self.followed.contains(channel)
            })
            .map(|item| item.channel().to_string())
            .filter(|channel| seen.insert(channel.clone()))
            .take(LOOKUPS_PER_LIST)
            .collect()
    }

    /// `items` without the foreign ones, once the countries of their channels are looked up or the
    /// time for that is over.
    pub async fn keep_home<T: Recommended>(
        &self,
        yt: &YoutubeService,
        pool: &SqlitePool,
        items: Vec<T>,
    ) -> Vec<T> {
        let unknown = self.unknown_channels(&items);
        let mut countries = None;
        if !unknown.is_empty() {
            let (yt, task_pool) = (yt.clone(), pool.clone());
            let lookups = tauri::async_runtime::spawn(async move {
                look_up_countries(&yt, &task_pool, unknown).await;
            });
            if tokio::time::timeout(LOOKUP_BUDGET, lookups).await.is_err() {
                tracing::debug!("Channel countries still loading; the list goes on without them");
            }
            countries = channel_countries::all(pool, now_ms()).await.ok();
        }
        let known = countries.as_ref().unwrap_or(&self.countries);
        items
            .into_iter()
            .filter(|item| !self.hides_given(item, known))
            .collect()
    }
}

async fn look_up_countries(yt: &YoutubeService, pool: &SqlitePool, channels: Vec<String>) {
    // Another list may have looked some of them up since the filter was loaded.
    let checked = channel_countries::checked_among(pool, &channels, now_ms())
        .await
        .unwrap_or_default();
    let channels = channels.into_iter().filter(|id| !checked.contains(id));
    crate::api::http::bounded_join(channels, LOOKUP_CONCURRENCY, |channel| async move {
        match yt.get_channel_country(&channel).await {
            Ok(country) => {
                let _ =
                    channel_countries::record(pool, &channel, country.as_deref(), now_ms()).await;
            }
            // Not recorded, so it is asked again next time.
            Err(error) => tracing::debug!(%channel, %error, "Channel country lookup failed"),
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::video::VideoSummary;

    fn filter(mode: ForeignMode) -> ForeignFilter {
        ForeignFilter {
            choice: ForeignChoice {
                mode,
                language: "en".into(),
                country: "US".into(),
            },
            followed: HashSet::from(["UCfollowed".to_string()]),
            countries: HashMap::from([
                ("UCindia".into(), Some("India".into())),
                ("UCfollowed".into(), Some("India".into())),
                ("UCus".into(), Some("United States".into())),
                ("UCnone".into(), None),
            ]),
        }
    }

    fn video(title: &str, channel: &str) -> VideoSummary {
        VideoSummary {
            title: title.into(),
            channel_id: Some(channel.into()),
            ..Default::default()
        }
    }

    #[test]
    fn titles_in_another_language_are_foreign() {
        for title in [
            "Обзор нового iPhone 17",
            "新しいカメラを買いました",
            "오늘의 브이로그",
            "சமையல் குறிப்புகள்",
            "วิธีทำอาหารไทย",
            "আজকের খবর",
            "Cómo hacer una mesa de madera para el jardín",
            "Wie man einen Tisch für den Garten baut und was es kostet",
        ] {
            assert!(is_other_language(title, "en"), "{title}");
        }
    }

    #[test]
    fn titles_the_viewer_can_read_are_not_foreign() {
        for title in [
            "How to build a table for the garden",
            "Minecraft 1.21 Survival #14",
            "Learn to say ありがとう like a native speaker",
            "Beyoncé - Déjà Vu (Live)",
            "Despacito",
            "10 π facts",
            "",
        ] {
            assert!(!is_other_language(title, "en"), "{title}");
        }
        assert!(!is_other_language("Обзор нового телефона", "ru"));
        assert!(!is_other_language("動画の作り方", "ja"));
        assert!(!is_other_language("如何制作视频", "zh-CN"));
    }

    #[test]
    fn a_channel_in_another_country_is_hidden_unless_followed() {
        let filter = filter(ForeignMode::HideOtherCountries);
        assert!(filter.hides(&video("Top 10 phones", "UCindia")));
        assert!(!filter.hides(&video("Top 10 phones", "UCfollowed")));
        assert!(!filter.hides(&video("Обзор нового iPhone 17", "UCfollowed")));
        assert!(!filter.hides(&video("Top 10 phones", "UCus")));
        // A channel that names no country, or was never looked up, is judged by its titles alone.
        assert!(!filter.hides(&video("Top 10 phones", "UCnone")));
        assert!(!filter.hides(&video("Top 10 phones", "UCnew")));
        assert!(filter.hides(&video("Обзор нового iPhone 17", "UCnew")));
    }

    #[test]
    fn the_milder_choices_keep_more() {
        let language = filter(ForeignMode::HideOtherLanguages);
        assert!(!language.hides(&video("Top 10 phones", "UCindia")));
        assert!(language.hides(&video("Обзор нового iPhone 17", "UCus")));
        let show = filter(ForeignMode::Show);
        assert!(!show.hides(&video("Обзор нового iPhone 17", "UCindia")));
    }

    #[test]
    fn only_channels_that_could_change_the_answer_are_looked_up() {
        let items = [
            video("Top 10 phones", "UCnew"),
            video("More phones", "UCnew"),
            video("Обзор нового iPhone 17", "UCrussian"),
            video("Top 10 phones", "UCindia"),
            video("Top 10 phones", "UCnone"),
            video("Top 10 phones", "UCfollowed"),
            video("Top 10 phones", ""),
        ];
        assert_eq!(
            filter(ForeignMode::HideOtherCountries).unknown_channels(&items),
            ["UCnew"]
        );
        assert!(
            filter(ForeignMode::HideOtherLanguages)
                .unknown_channels(&items)
                .is_empty()
        );
    }

    #[test]
    fn hiding_other_countries_is_the_default() {
        assert_eq!(ForeignMode::parse(None), ForeignMode::HideOtherCountries);
        assert_eq!(ForeignMode::parse(Some("show")), ForeignMode::Show);
    }

    #[test]
    fn the_country_names_are_the_region_settings() {
        let options = include_str!("../../../src/lib/regionOptions.ts");
        assert_eq!(options.matches("value: '").count(), COUNTRY_NAMES.len());
        for (code, name) in COUNTRY_NAMES {
            assert!(
                options.contains(&format!("{{ value: '{code}', label: '{name}' }}")),
                "{code}"
            );
        }
    }
}
