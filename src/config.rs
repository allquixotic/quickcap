use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub hotkeys: Hotkeys,
    #[serde(default)]
    pub recording: Recording,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hotkeys {
    pub desktop_clipboard: String,
    pub desktop_file: String,
    pub region_clipboard: String,
    pub region_file: String,
    pub desktop_video: String,
    pub region_video: String,
    #[serde(default)]
    pub window_video: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Off,
    #[default]
    Default,
    Device(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Compact,
    Balanced,
    Detail,
}

pub const FRAME_RATES: [u32; 4] = [10, 15, 20, 30];
pub const COUNTDOWNS: [u8; 4] = [0, 3, 5, 10];
pub const LIMITS: [u32; 2] = [720, 1080];
pub const QUALITIES: [Quality; 3] = [Quality::Compact, Quality::Balanced, Quality::Detail];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recording {
    pub fps: u32,
    pub max_height: u32,
    pub quality: Quality,
    pub countdown: u8,
    pub cursor: bool,
    pub input: Input,
    pub system_audio: bool,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            fps: 15,
            max_height: 1080,
            quality: Quality::Balanced,
            countdown: 3,
            cursor: true,
            input: Input::Default,
            system_audio: false,
        }
    }
}

impl Recording {
    pub fn has_audio(&self) -> bool {
        self.input != Input::Off || self.system_audio
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            FRAME_RATES.contains(&self.fps),
            "Expected 10, 15, 20 or 30 fps"
        );
        ensure!(
            LIMITS.contains(&self.max_height),
            "Expected 720 or 1080 for max_height"
        );
        ensure!(
            COUNTDOWNS.contains(&self.countdown),
            "Expected countdown of 0, 3, 5 or 10 seconds"
        );
        if let Input::Device(id) = &self.input {
            ensure!(
                !id.trim().is_empty() && !id.contains('\0'),
                "Invalid audio input ID"
            );
        }
        Ok(())
    }
}

impl Default for Config {
    fn default() -> Self {
        let key = |n| format!("Ctrl+Alt+Shift+{n}");
        Self {
            recording: Recording::default(),
            hotkeys: Hotkeys {
                desktop_clipboard: key(1),
                desktop_file: key(2),
                region_clipboard: key(3),
                region_file: key(4),
                desktop_video: key(5),
                region_video: key(6),
                window_video: Some(key(7)),
            },
        }
    }
}

impl Config {
    pub fn strings(&self) -> [&str; 7] {
        let h = &self.hotkeys;
        let mut keys: [&str; 7] = [
            &h.desktop_clipboard,
            &h.desktop_file,
            &h.region_clipboard,
            &h.region_file,
            &h.desktop_video,
            &h.region_video,
            "",
        ];
        // A six-key config may already use the new default. Seven candidates
        // ensure there is always a free shortcut among the configured keys.
        keys[6] = h.window_video.as_deref().unwrap_or_else(|| {
            [
                "Ctrl+Alt+Shift+7",
                "Ctrl+Alt+Shift+8",
                "Ctrl+Alt+Shift+9",
                "Ctrl+Alt+Shift+0",
                "Ctrl+Alt+Shift+4",
                "Ctrl+Alt+Shift+5",
                "Ctrl+Alt+Shift+6",
            ]
            .into_iter()
            .find(|key| {
                let candidate = Binding::parse(key).ok();
                keys[..6]
                    .iter()
                    .all(|s| Binding::parse(s).ok() != candidate)
            })
            .unwrap()
        });
        keys
    }
    pub fn bindings(&self) -> Result<Vec<Binding>> {
        self.recording.validate()?;
        let mut seen = HashSet::new();
        self.strings()
            .into_iter()
            .map(|s| {
                let binding = Binding::parse(s)?;
                ensure!(seen.insert(binding), "Duplicate hotkey: {s}");
                Ok(binding)
            })
            .collect()
    }
    pub fn save_recording(&mut self, path: &Path, recording: Recording) -> Result<()> {
        use std::io::Write;
        recording.validate()?;
        if recording == self.recording {
            return Ok(());
        }
        let disk: Self = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            &disk == self,
            "Config changed on disk. Reload before editing recording settings."
        );
        let mut next = self.clone();
        next.recording = recording;
        next.hotkeys.window_video = Some(self.strings()[6].to_owned());
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let write = (|| -> Result<()> {
            file.write_all(&serde_json::to_vec_pretty(&next)?)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)?;
            Ok(())
        })();
        if write.is_err() {
            let _ = fs::remove_file(tmp);
        }
        write.context("Save recording settings")?;
        *self = next;
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        let config = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("Invalid config.json")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let config = Self::default();
                // create_new ensures another instance/user edit never gets overwritten.
                use std::io::Write;
                match fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                {
                    Ok(mut f) => f.write_all(serde_json::to_string_pretty(&config)?.as_bytes())?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        return Self::load(path);
                    }
                    Err(e) => return Err(e.into()),
                }
                config
            }
            Err(e) => return Err(e.into()),
        };
        config.bindings()?;
        Ok(config)
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Binding {
    pub modifiers: u32,
    pub key: u32,
}

impl Binding {
    pub fn parse(text: &str) -> Result<Self> {
        let mut modifiers = 0;
        let mut key = None;
        for part in text.split('+').map(|s| s.trim().to_ascii_uppercase()) {
            let modifier = match part.as_str() {
                "ALT" => 1,
                "CTRL" | "CONTROL" => 2,
                "SHIFT" => 4,
                "WIN" => 8,
                _ => 0,
            };
            if modifier != 0 {
                ensure!(modifiers & modifier == 0, "Repeated modifier in {text}");
                modifiers |= modifier;
            } else {
                ensure!(key.is_none(), "Multiple keys in {text}");
                key = Some(
                    if let Some(number) = part.strip_prefix('F').and_then(|s| s.parse::<u32>().ok())
                    {
                        ensure!((1..=24).contains(&number), "Expected F1–F24 in {text}");
                        0x70 + number - 1
                    } else if part.len() == 1 && part.as_bytes()[0].is_ascii_alphanumeric() {
                        part.as_bytes()[0] as u32
                    } else {
                        bail!("Unsupported key in {text}; use A–Z, 0–9, F1–F24")
                    },
                );
            }
        }
        ensure!(
            modifiers & (1 | 2 | 8) != 0,
            "Hotkey needs Ctrl, Alt or Win: {text}"
        );
        Ok(Self {
            modifiers,
            key: key.context("Hotkey missing key")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_use_number_row_with_all_three_modifiers() {
        let b = Config::default().bindings().unwrap();
        assert_eq!(b.len(), 7);
        for (binding, key) in b.iter().zip(b'1'..=b'7') {
            assert_eq!(binding.modifiers, 7);
            assert_eq!(binding.key, u32::from(key));
        }
    }
    #[test]
    fn duplicate_and_malformed_bindings_rejected() {
        let mut c = Config::default();
        c.hotkeys.region_video = c.hotkeys.desktop_video.clone();
        assert!(c.bindings().is_err());
        for text in [
            "F1",
            "Ctrl+F25",
            "Ctrl+X+Y",
            "Ctrl+Ctrl+F1",
            "Ctrl+",
            "Shift+A",
        ] {
            assert!(Binding::parse(text).is_err(), "{text}");
        }
        assert_eq!(Binding::parse(" alt + CTRL + f13 ").unwrap().key, 0x7c);
    }
    #[test]
    fn unknown_config_fields_rejected() {
        let text = serde_json::to_string(&Config::default())
            .unwrap()
            .replace("\"hotkeys\"", "\"typo\"");
        assert!(serde_json::from_str::<Config>(&text).is_err());
    }

    #[test]
    fn v2_legacy_hotkeys_and_v16_recording_persistence() {
        let mut old = serde_json::to_value(Config::default()).unwrap();
        old.as_object_mut().unwrap().remove("recording");
        old["hotkeys"]
            .as_object_mut()
            .unwrap()
            .remove("window_video");
        old["hotkeys"]["desktop_file"] = "Shift+Ctrl+Alt+7".into();
        let path =
            std::env::temp_dir().join(format!("quickcap-config-{}.json", std::process::id()));
        fs::write(&path, old.to_string()).unwrap();
        let mut config = Config::load(&path).unwrap();
        assert_eq!(config.recording, Recording::default());
        assert_eq!(config.strings()[6], "Ctrl+Alt+Shift+8");
        let settings = Recording {
            countdown: 0,
            input: Input::Device("stable id".into()),
            ..Default::default()
        };
        config.save_recording(&path, settings.clone()).unwrap();
        assert_eq!(Config::load(&path).unwrap().recording, settings);
        fs::write(&path, old.to_string()).unwrap();
        assert!(config.save_recording(&path, Recording::default()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), old.to_string());
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn v5_audio_sources_are_independent() {
        let mut options = Recording::default();
        assert_eq!(options.input, Input::Default);
        assert!(!options.system_audio);
        for (input, playback, audio) in [
            (Input::Default, false, true),
            (Input::Off, false, false),
            (Input::Off, true, true),
            (Input::Device("id".into()), true, true),
        ] {
            options.input = input;
            options.system_audio = playback;
            assert_eq!(options.has_audio(), audio);
        }
    }
    #[test]
    fn invalid_recording_settings_rejected() {
        for bad in [
            r#"{"fps":0}"#,
            r#"{"countdown":4}"#,
            r#"{"max_height":2160}"#,
            r#"{"input":{"device":""}}"#,
            r#"{"input":"loopback"}"#,
            r#"{"typo":3}"#,
        ] {
            assert!(
                serde_json::from_str::<Recording>(bad).map_or(true, |s| s.validate().is_err()),
                "{bad}"
            );
        }
    }
}
