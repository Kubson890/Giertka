use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use serde::Deserialize;

pub const GITHUB_LATEST_API: &str =
    "https://api.github.com/repos/Kubson890/Giertka/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/Kubson890/Giertka/releases";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseMeta {
    pub tag_name: String,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub asset_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate(String),
    UpdateAvailable(ReleaseMeta),
    Downloading { tag: String, name: String },
    ReadyToRestart { tag: String, appimage_path: PathBuf },
    Error(String),
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(latest_tag: &str, current_version: &str) -> bool {
    match (parse_semver(latest_tag), parse_semver(current_version)) {
        (Some(latest), Some(cur)) => latest > cur,
        _ => false,
    }
}

pub fn parse_github_release_json(json_str: &str) -> Result<ReleaseMeta, String> {
    let rel: GhRelease =
        serde_json::from_str(json_str).map_err(|e| format!("Błąd JSON wydania GitHub: {e}"))?;
    let appimage_asset = rel
        .assets
        .iter()
        .find(|a| {
            let low = a.name.to_ascii_lowercase();
            low.ends_with(".appimage") && (low.contains("x86_64") || low.contains("giertka"))
        })
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".appimage"))
        });

    Ok(ReleaseMeta {
        tag_name: rel.tag_name,
        release_url: rel.html_url,
        asset_name: appimage_asset.map(|a| a.name.clone()),
        download_url: appimage_asset.map(|a| a.browser_download_url.clone()),
        asset_size: appimage_asset.map(|a| a.size).unwrap_or(0),
    })
}

pub struct AppUpdater {
    status: Arc<Mutex<UpdateStatus>>,
}

impl AppUpdater {
    pub fn new() -> Self {
        Self {
            status: Arc::new(Mutex::new(UpdateStatus::Idle)),
        }
    }

    pub fn status(&self) -> UpdateStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(UpdateStatus::Idle)
    }

    pub fn current_appimage_path() -> Option<PathBuf> {
        std::env::var_os("APPIMAGE")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.exists())
    }

    /// Starts a non-blocking GitHub Releases check. When `silent_if_unavailable` is true, 404/offline leaves `UpToDate`.
    pub fn check_for_updates(&self, silent_if_unavailable: bool) {
        if let Ok(mut st) = self.status.lock() {
            if matches!(
                *st,
                UpdateStatus::Checking | UpdateStatus::Downloading { .. }
            ) {
                return;
            }
            *st = UpdateStatus::Checking;
        }
        let shared = Arc::clone(&self.status);
        let cur_ver = env!("CARGO_PKG_VERSION").to_string();

        thread::spawn(move || {
            let output = Command::new("curl")
                .args([
                    "-fsSL",
                    "--connect-timeout",
                    "5",
                    "--max-time",
                    "12",
                    "-H",
                    "Accept: application/vnd.github+json",
                    "-H",
                    "User-Agent: Giertka-Updater",
                    GITHUB_LATEST_API,
                ])
                .output();

            let next_status = match output {
                Ok(out) if out.status.success() => {
                    let body = String::from_utf8_lossy(&out.stdout);
                    match parse_github_release_json(&body) {
                        Ok(meta) => {
                            if is_newer_version(&meta.tag_name, &cur_ver) {
                                UpdateStatus::UpdateAvailable(meta)
                            } else {
                                UpdateStatus::UpToDate(cur_ver)
                            }
                        }
                        Err(e) => {
                            if silent_if_unavailable {
                                UpdateStatus::UpToDate(cur_ver)
                            } else {
                                UpdateStatus::Error(e)
                            }
                        }
                    }
                }
                Ok(_) if silent_if_unavailable => UpdateStatus::UpToDate(cur_ver),
                Ok(out) => {
                    let err_txt = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    if err_txt.contains("404") {
                        UpdateStatus::UpToDate(cur_ver)
                    } else {
                        UpdateStatus::Error(format!("Brak połączenia z GitHub: {err_txt}"))
                    }
                }
                Err(e) => {
                    if silent_if_unavailable {
                        UpdateStatus::UpToDate(cur_ver)
                    } else {
                        UpdateStatus::Error(format!("Nie można uruchomić curl: {e}"))
                    }
                }
            };

            if let Ok(mut st) = shared.lock() {
                *st = next_status;
            }
        });
    }

    /// Downloads the AppImage release into `<APPIMAGE>.new` and swaps it atomically in place.
    pub fn download_and_apply(&self, meta: &ReleaseMeta) {
        let Some(appimage_path) = Self::current_appimage_path() else {
            if let Ok(mut st) = self.status.lock() {
                *st = UpdateStatus::Error(
                    "Automatyczna instalacja działa z pliku .AppImage (pobierz ręcznie z GitHub)".into(),
                );
            }
            return;
        };
        let Some(url) = meta.download_url.clone() else {
            if let Ok(mut st) = self.status.lock() {
                *st = UpdateStatus::Error(format!(
                    "Wydanie {} nie zawiera załącznika .AppImage",
                    meta.tag_name
                ));
            }
            return;
        };
        let asset_name = meta
            .asset_name
            .clone()
            .unwrap_or_else(|| "giertka.AppImage".to_string());
        let tag = meta.tag_name.clone();

        if let Ok(mut st) = self.status.lock() {
            if matches!(*st, UpdateStatus::Downloading { .. }) {
                return;
            }
            *st = UpdateStatus::Downloading {
                tag: tag.clone(),
                name: asset_name.clone(),
            };
        }

        let shared = Arc::clone(&self.status);
        thread::spawn(move || {
            let tmp_path = appimage_path.with_extension("AppImage.new");
            let _ = fs::remove_file(&tmp_path);
            let out = Command::new("curl")
                .args([
                    "-fsSL",
                    "--connect-timeout",
                    "8",
                    "--max-time",
                    "300",
                    "-H",
                    "User-Agent: Giertka-Updater",
                    "-o",
                ])
                .arg(&tmp_path)
                .arg(&url)
                .output();

            let res = match out {
                Ok(o) if o.status.success() => verify_and_replace_appimage(&tmp_path, &appimage_path)
                    .map(|_| UpdateStatus::ReadyToRestart {
                        tag,
                        appimage_path: appimage_path.clone(),
                    }),
                Ok(o) => {
                    let _ = fs::remove_file(&tmp_path);
                    Err(format!(
                        "Pobieranie nie powiodło się: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    ))
                }
                Err(e) => {
                    let _ = fs::remove_file(&tmp_path);
                    Err(format!("Nie można uruchomić curl: {e}"))
                }
            };

            if let Ok(mut st) = shared.lock() {
                *st = match res {
                    Ok(done) => done,
                    Err(err) => UpdateStatus::Error(err),
                };
            }
        });
    }

    pub fn open_releases_page() {
        let _ = Command::new("xdg-open").arg(GITHUB_RELEASES_PAGE).spawn();
    }

    pub fn relaunch_appimage(path: &PathBuf) -> bool {
        Command::new(path).spawn().is_ok()
    }
}

fn verify_and_replace_appimage(tmp_path: &PathBuf, target_path: &PathBuf) -> Result<(), String> {
    let bytes = fs::read(tmp_path).map_err(|e| format!("Błąd odczytu pobranego pliku: {e}"))?;
    if bytes.len() < 1024 * 512 || !bytes.starts_with(b"\x7fELF") {
        let _ = fs::remove_file(tmp_path);
        return Err("Pobrany plik nie jest prawidłowym obrazem ELF/AppImage".into());
    }
    drop(bytes);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        fs::set_permissions(tmp_path, perms)
            .map_err(|e| format!("Błąd ustawiania uprawnień +x: {e}"))?;
    }

    fs::rename(tmp_path, target_path).map_err(|e| {
        let _ = fs::remove_file(tmp_path);
        format!("Nie udało się podmienić pliku AppImage: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_cleanly() {
        assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("1.0.0"), Some((1, 0, 0)));
        assert!(is_newer_version("v1.0.1", "1.0.0"));
        assert!(is_newer_version("v1.2.0", "1.0.5"));
        assert!(!is_newer_version("v1.0.0", "1.0.0"));
        assert!(!is_newer_version("v0.9.9", "1.0.0"));
    }

    #[test]
    fn parses_github_release_appimage_asset() {
        let sample = r#"{
            "tag_name": "v1.1.0",
            "html_url": "https://github.com/Kubson890/Giertka/releases/tag/v1.1.0",
            "assets": [
                {
                    "name": "giertka-1.1.0-x86_64.AppImage",
                    "browser_download_url": "https://github.com/Kubson890/Giertka/releases/download/v1.1.0/giertka-1.1.0-x86_64.AppImage",
                    "size": 31457280
                },
                {
                    "name": "checksums.txt",
                    "browser_download_url": "https://example.com/checksums.txt",
                    "size": 128
                }
            ]
        }"#;
        let meta = parse_github_release_json(sample).expect("parse release json");
        assert_eq!(meta.tag_name, "v1.1.0");
        assert_eq!(
            meta.asset_name.as_deref(),
            Some("giertka-1.1.0-x86_64.AppImage")
        );
        assert!(meta
            .download_url
            .as_deref()
            .is_some_and(|u| u.ends_with(".AppImage")));
        assert_eq!(meta.asset_size, 31_457_280);
    }
}
