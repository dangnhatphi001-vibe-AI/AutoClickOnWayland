use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::Profile;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub ephemeral_mode: bool,
    pub last_profile_file: Option<String>,
    pub run_in_background: bool,
    pub auto_hide_on_start: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            ephemeral_mode: false,
            last_profile_file: None,
            run_in_background: true,
            auto_hide_on_start: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SavedProfileEntry {
    pub file_name: String,
    pub path: PathBuf,
    pub profile_name: String,
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("autoclick-on-wayland")
}

pub fn profiles_dir() -> PathBuf {
    config_dir().join("profiles")
}

pub fn app_state_path() -> PathBuf {
    config_dir().join("app_state.json")
}

pub fn sanitize_slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch.is_alphanumeric() {
            // Transliterate common Vietnamese / Unicode letters cleanly or keep safe UTF-8 lowercase
            for lc in ch.to_lowercase() {
                if lc != '/' && lc != '\\' && lc != '\0' {
                    slug.push(lc);
                }
            }
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "profile".to_string()
    } else {
        slug
    }
}

pub fn load_app_state() -> AppState {
    load_app_state_at(&app_state_path())
}

pub fn load_app_state_at(path: &Path) -> AppState {
    match fs::read_to_string(path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => AppState::default(),
    }
}

pub fn save_app_state(state: &AppState) -> io::Result<()> {
    save_app_state_at(state, &app_state_path())
}

pub fn save_app_state_at(state: &AppState, path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(path, json)
}

pub fn list_saved_profiles() -> Vec<SavedProfileEntry> {
    list_saved_profiles_in(&profiles_dir())
}

pub fn list_saved_profiles_in(dir: &Path) -> Vec<SavedProfileEntry> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(file_name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
        else {
            continue;
        };
        if let Ok(profile) = load_profile_from_path(&path) {
            result.push(SavedProfileEntry {
                file_name,
                path,
                profile_name: profile.name,
            });
        }
    }
    result.sort_by(|a, b| a.profile_name.to_lowercase().cmp(&b.profile_name.to_lowercase()));
    result
}

pub fn save_profile_to_dir(profile: &Profile) -> io::Result<PathBuf> {
    save_profile_into_dir(profile, &profiles_dir())
}

pub fn save_profile_into_dir(profile: &Profile, dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let slug = sanitize_slug(&profile.name);
    let path = dir.join(format!("{slug}.json"));
    save_profile_to_path(profile, &path)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(path)
}

pub fn load_profile_from_path(path: &Path) -> Result<Profile, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("Không đọc được tệp {}: {e}", path.display()))?;
    Profile::from_json_str(&content)
}

pub fn save_profile_to_path(profile: &Profile, path: &Path) -> Result<(), String> {
    let mut sanitized = profile.clone();
    sanitized.sanitize();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Không tạo được thư mục {}: {e}", parent.display()))?;
    }
    let json = sanitized
        .to_json_pretty()
        .map_err(|e| format!("Lỗi tuần tự hóa JSON: {e}"))?;
    fs::write(path, json)
        .map_err(|e| format!("Không ghi được tệp {}: {e}", path.display()))
}

pub fn delete_profile_file(path: &Path) -> io::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ClickPoint, RunMode};

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        p.push(format!("autoclick_wayland_test_{tag}_{pid}_{nanos}"));
        p
    }

    #[test]
    fn save_list_load_delete_profile_in_temp_dir() {
        let dir = unique_temp_dir("profiles");
        let mut p = Profile::default();
        p.name = "Auto Farm 01".to_string();
        p.mode = RunMode::Macro;
        p.click_points.push(ClickPoint::new(1, 1, 120.0, 240.0, true));

        let saved_path = save_profile_into_dir(&p, &dir).expect("save profile");
        assert!(saved_path.exists());

        let listed = list_saved_profiles_in(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].profile_name, "Auto Farm 01");

        let loaded = load_profile_from_path(&saved_path).expect("load profile");
        assert_eq!(loaded.name, "Auto Farm 01");
        assert_eq!(loaded.mode, RunMode::Macro);
        assert_eq!(loaded.click_points.len(), 1);

        delete_profile_file(&saved_path).expect("delete");
        assert!(list_saved_profiles_in(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_state_roundtrip_and_ephemeral_flag() {
        let dir = unique_temp_dir("state");
        let state_path = dir.join("app_state.json");
        let state = AppState {
            ephemeral_mode: true,
            last_profile_file: Some("demo.json".to_string()),
            run_in_background: false,
            auto_hide_on_start: false,
        };
        save_app_state_at(&state, &state_path).expect("save state");
        let loaded = load_app_state_at(&state_path);
        assert!(loaded.ephemeral_mode);
        assert_eq!(loaded.last_profile_file.as_deref(), Some("demo.json"));
        assert!(!loaded.run_in_background);
        assert!(!loaded.auto_hide_on_start);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_app_state_defaults_to_background_enabled() {
        let dir = unique_temp_dir("legacy_state");
        fs::create_dir_all(&dir).expect("mkdir");
        let state_path = dir.join("app_state.json");
        fs::write(
            &state_path,
            r#"{"ephemeral_mode": false, "last_profile_file": "mặc-định.json"}"#,
        )
        .expect("write");

        let loaded = load_app_state_at(&state_path);
        assert!(!loaded.ephemeral_mode);
        assert!(loaded.run_in_background);
        assert!(loaded.auto_hide_on_start);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_slug_removes_unsafe_chars() {
        assert_eq!(sanitize_slug("  My/Weird\\Profile! "), "my-weird-profile");
        assert_eq!(sanitize_slug("///"), "profile");
    }
}
