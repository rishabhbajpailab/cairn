use serde::Deserialize;

/// `config/cairn.toml`: non-secret settings, committed and embedded into the API Worker at
/// build time. Secrets are Worker secrets (`wrangler secret put`), never in this file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoreConfig {
    #[serde(default = "default_tz")]
    pub timezone: String,
    #[serde(default)]
    pub surreal: Option<SurrealSection>,
    #[serde(default)]
    pub discord: DiscordSection,
    #[serde(default)]
    pub notify: NotifySection,
    #[serde(default)]
    pub gc: Option<cairn_gc::GcConfig>,
    #[serde(default, rename = "webhook")]
    pub webhooks: Vec<WebhookSource>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurrealSection {
    /// Endpoint of the SurrealDB host. Blank in the committed config: each deployment sets its
    /// own, normally with `SURREAL_URL`. Read it through [`SurrealSection::endpoint`].
    #[serde(default)]
    pub url: String,
    pub namespace: String,
    pub database: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the SurrealDB address is not set: set SURREAL_URL, or [surreal] url in the config")]
pub struct NoSurrealUrl;

impl SurrealSection {
    /// The address to use: `over` (`SURREAL_URL`) if it isn't blank, otherwise `url`. Neither
    /// set is an error, so a deployment that forgot it stops at startup and says why.
    pub fn endpoint(&self, over: Option<&str>) -> Result<String, NoSurrealUrl> {
        [over.unwrap_or_default(), &self.url]
            .into_iter()
            .map(str::trim)
            .find(|u| !u.is_empty())
            .map(str::to_owned)
            .ok_or(NoSurrealUrl)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscordSection {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub dm_user_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifySection {
    #[serde(default = "default_max_reminders")]
    pub max_reminders_per_day: u32,
    /// Local times "HH:MM": reminders due inside this window wait until it ends.
    #[serde(default)]
    pub quiet_hours: Option<[String; 2]>,
}

impl Default for NotifySection {
    fn default() -> Self {
        Self { max_reminders_per_day: default_max_reminders(), quiet_hours: None }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookSource {
    pub source: String,
    pub token_sha256: String,
    /// Compiled when the config is parsed: a bad path stops startup (`crate::webhook_map`).
    #[serde(default)]
    pub map: crate::webhook_map::WebhookMap,
}

fn default_tz() -> String {
    "UTC".into()
}
fn default_max_reminders() -> u32 {
    8
}

impl CoreConfig {
    pub fn parse(raw: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(raw)
    }

    pub fn tz(&self) -> chrono_tz::Tz {
        self.timezone.parse().unwrap_or(chrono_tz::UTC)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_config_parses() {
        let cfg =
            CoreConfig::parse(include_str!("../../../config/cairn.toml")).expect("config/cairn.toml must stay valid");
        assert_eq!(cfg.tz(), chrono_tz::America::Los_Angeles);
        assert!(cfg.gc.is_some());
    }

    #[test]
    fn repo_config_ships_without_a_database_address() {
        let cfg =
            CoreConfig::parse(include_str!("../../../config/cairn.toml")).expect("config/cairn.toml must stay valid");
        let s = cfg.surreal.expect("[surreal]");
        assert_eq!(s.url, "");
        assert_eq!(s.endpoint(None), Err(NoSurrealUrl));
    }

    #[test]
    fn the_override_wins_and_blanks_count_as_unset() {
        let s = |url: &str| SurrealSection { url: url.into(), namespace: "cairn".into(), database: "main".into() };
        assert_eq!(s("http://file:8000").endpoint(Some(" http://env:8000 ")).as_deref(), Ok("http://env:8000"));
        assert_eq!(s("http://file:8000").endpoint(Some("  ")).as_deref(), Ok("http://file:8000"));
        assert_eq!(s("http://file:8000").endpoint(None).as_deref(), Ok("http://file:8000"));
        assert_eq!(s(" ").endpoint(Some("")), Err(NoSurrealUrl));
    }
}
