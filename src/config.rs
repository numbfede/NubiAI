//! Settings, kept as plain JSON in %APPDATA%\NUBI\config.json. The NVIDIA key lives elsewhere, encrypted.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "auto" = the fast one first, Claude when it gets stuck; or "fast"; or "claude"
    pub brain: String,
    pub fast_url: String,
    pub fast_model: String,
    pub fast_backup: String,
    pub fast_vision: String,
    pub model: String,
    pub effort: String,
    pub use_api_key: bool,
    pub max_turns: usize,
    pub always_ask: bool,

    pub hands_free: bool,
    pub speak: bool,
    pub talk_key: String,
    pub voice_model: String,
    pub language: String,

    pub accent: String,
    pub accent2: String,
    pub cloud: String,
    pub hat: String,
    pub frost: f32,
    pub scale: f32,
    pub motion: f32,
    pub recordable: bool,
    /// where NUBI sits, as a fraction of the screen
    pub at: (f32, f32),
    pub welcomed: bool,
    pub auto_update: bool,
    /// a version that didn't start on this PC
    pub skip_update: String,
}

impl Default for Config {
    fn default() -> Self {
        let s = String::from;
        Config {
            brain: s("auto"),
            fast_url: s("https://integrate.api.nvidia.com/v1"),
            fast_model: s("qwen/qwen4-35b-a3b"),
            fast_backup: s("nvidia/nemotron-3.5-lightning-30b-a3b"),
            fast_vision: s("nvidia/nemotron-3-nano-omni-30b-a3b-reasoning"),
            model: s("sonnet"),
            effort: s("low"),
            use_api_key: false,
            max_turns: 25,
            always_ask: false,
            hands_free: true,
            speak: true,
            talk_key: s("right ctrl"),
            voice_model: s("small"),
            language: s("auto"),
            accent: s("#9b5cff"),
            accent2: s("#e05cff"),
            cloud: s("#a06bff"),
            hat: s("#1a1224"),
            frost: 0.5,
            scale: 1.0,
            motion: 1.0,
            recordable: false,
            at: (0.5, 0.0),
            welcomed: false,
            auto_update: true,
            skip_update: String::new(),
        }
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".config"));
    let dir = base.join("NUBI");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

impl Config {
    pub fn parse(text: &str) -> Config {
        // One bad value must not throw away all the others.
        let mut good = serde_json::to_value(Config::default()).unwrap();
        if let Ok(serde_json::Value::Object(user)) = serde_json::from_str(text) {
            for (k, v) in user {
                if good.get(&k).is_none() {
                    continue;
                }
                let old = good[&k].clone();
                good[&k] = v;
                if serde_json::from_value::<Config>(good.clone()).is_err() {
                    good[&k] = old;
                }
            }
        }
        let mut c: Config = serde_json::from_value(good).unwrap_or_default();
        if !["auto", "fast", "claude"].contains(&c.brain.as_str()) {
            c.brain = "auto".into();
        }
        c.scale = c.scale.clamp(0.75, 1.8);
        c.motion = c.motion.clamp(0.0, 1.5);
        c.frost = c.frost.clamp(0.0, 1.0);
        c.at = (c.at.0.clamp(0.0, 1.0), c.at.1.clamp(0.0, 1.0));
        c.max_turns = c.max_turns.clamp(1, 100);
        c
    }
    pub fn load() -> Config {
        // 0.2 kept different names; whatever still matches is kept.
        std::fs::read_to_string(data_dir().join("config.json")).map(|t| Config::parse(&t)).unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        let path = data_dir().join("config.json");
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)
    }
}
