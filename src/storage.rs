#[cfg(windows)]
use crate::win;
use crate::{Res, dotenv, files};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub const SYSTEM: &str = "windows_credential_manager";
#[cfg(target_os = "macos")]
pub const SYSTEM: &str = "macos_keychain";
#[cfg(target_os = "linux")]
pub const SYSTEM: &str = "linux_secret_service";
#[cfg(windows)]
pub const MODES: &[&str] = &[SYSTEM, "user_environment", "dotenv"];
#[cfg(unix)]
pub const MODES: &[&str] = &[SYSTEM, "dotenv"];

pub fn label(mode: &str) -> &'static str {
    match mode {
        "dotenv" => "Файл .env проекта",
        #[cfg(windows)]
        "user_environment" => "Переменная пользователя",
        #[cfg(windows)]
        _ => "Диспетчер учётных данных Windows",
        #[cfg(target_os = "macos")]
        _ => "Связка ключей macOS",
        #[cfg(target_os = "linux")]
        _ => "Secret Service",
    }
}
pub struct Request {
    pub name: String,
    pub project: PathBuf,
    pub mode: &'static str,
    pub reason: String,
    pub client: String,
}

pub fn valid_name(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

#[cfg(windows)]
pub fn project(input: &str) -> Res<PathBuf> {
    let err = "invalid_project_path";
    let local = |s: &str| {
        s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && s.as_bytes().get(1) == Some(&b':')
            && Path::new(s).is_absolute()
            && !s[2..].contains(':')
            && !s.chars().any(char::is_control)
    };
    if !local(input) {
        return Err(err);
    }
    let full = Path::new(input).canonicalize().map_err(|_| err)?;
    let s = full.to_str().ok_or(err)?.strip_prefix(r"\\?\").ok_or(err)?;
    if !local(s) || !full.is_dir() || s.len() > 4096 {
        return Err(err);
    }
    Ok(PathBuf::from(s))
}

#[cfg(unix)]
pub fn project(input: &str) -> Res<PathBuf> {
    let bad = "invalid_project_path";
    let path = Path::new(input);
    if !path.is_absolute() || input.chars().any(char::is_control) {
        return Err(bad);
    }
    let full = path.canonicalize().map_err(|_| bad)?;
    if !full.is_dir()
        || full
            .to_str()
            .is_none_or(|s| s.len() > 4096 || s.chars().any(char::is_control))
    {
        return Err(bad);
    }
    Ok(full)
}

#[cfg(target_os = "linux")]
const UNAVAILABLE: &str = "secret_service_unavailable";
#[cfg(target_os = "macos")]
const UNAVAILABLE: &str = "keychain_unavailable";
#[cfg(unix)]
fn entry(name: &str) -> Res<keyring::Entry> {
    keyring::Entry::new("KeyPls", name).map_err(|_| UNAVAILABLE)
}
#[cfg(unix)]
fn system_exists(name: &str) -> Res<bool> {
    let item = entry(name)?;
    #[cfg(target_os = "linux")]
    let result = item.get_attributes().map(|_| ());
    #[cfg(target_os = "macos")]
    let result = item.get_secret().map(|mut bytes| {
        use zeroize::Zeroize;
        bytes.zeroize()
    });
    match result {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(_) => Err(UNAVAILABLE),
    }
}

impl Request {
    pub fn target(&self) -> String {
        match self.mode {
            "dotenv" => self.project.join(".env").display().to_string(),
            #[cfg(windows)]
            "user_environment" => format!(r"HKCU\Environment\{}", self.name),
            _ => format!("KeyPls/{}", self.name),
        }
    }
    pub fn result(&self) -> Value {
        json!({"success":true,"name":self.name,"storage":self.mode,"target":self.target()})
    }
    pub fn exists(&self) -> Res<bool> {
        match self.mode {
            #[cfg(windows)]
            SYSTEM => win::credential_exists(&self.target()),
            #[cfg(windows)]
            "user_environment" => win::env_exists(&self.name),
            #[cfg(unix)]
            SYSTEM => system_exists(&self.name),
            _ => match files::read(&self.project.join(".env"))? {
                Some(s) => Ok(dotenv::assignment(&s, &self.name)?.is_some()),
                None => Ok(false),
            },
        }
    }
    pub fn hint(&self) -> &'static str {
        match self.mode {
            SYSTEM => "Системное хранилище текущего пользователя. Доступно для всех проектов.",
            #[cfg(windows)]
            "user_environment" => {
                "Открытый текст. Перезапустите терминал и клиент, чтобы они увидели переменную."
            }
            _ => {
                let ignored = files::read(&self.project.join(".gitignore"))
                    .ok()
                    .flatten()
                    .is_some_and(|text| {
                        let mut found = false;
                        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
                            if line.starts_with('!') {
                                found = false
                            }
                            if matches!(
                                line,
                                ".env" | "/.env" | ".env*" | "/.env*" | "*.env" | "**/.env"
                            ) {
                                found = true
                            }
                        }
                        found
                    });
                if ignored {
                    "Есть правило .gitignore. Проверьте, не отслеживает ли Git файл .env. Секрет будет записан открытым текстом."
                } else {
                    "Риск утечки в Git. Не найдено правило для .env в .gitignore. Секрет будет записан открытым текстом."
                }
            }
        }
    }

    pub fn save(&self, value: &str, confirmed: bool) -> Res<()> {
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err("invalid_value");
        }
        if value.encode_utf16().count() > 32766 {
            return Err("value_too_long");
        }
        if self.mode == "dotenv" {
            let path = self.project.join(".env");
            let old = files::read(&path)?;
            let before = old.as_ref().map(|s| s.as_str());
            let new = dotenv::edit(before.unwrap_or(""), &self.name, value, confirmed)?;
            return files::commit(&path, before, &new);
        }
        if !confirmed && self.exists()? {
            return Err("overwrite_required");
        }
        #[cfg(windows)]
        return win::save(
            &self.name,
            &self.target(),
            self.mode == "user_environment",
            value,
        );
        #[cfg(unix)]
        entry(&self.name)?
            .set_password(value)
            .map_err(|_| UNAVAILABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn safe_project() {
        assert!(project("../relative").is_err());
        assert!(project("bad\0path").is_err());
        assert!(!valid_name("1INVALID") && !valid_name("A=B") && valid_name("API_KEY"));
    }
    #[test]
    fn project_file() {
        let root = std::env::temp_dir().join(format!("KeyPls тест {}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let req = Request {
            name: "TOKEN".into(),
            mode: "dotenv",
            project: project(root.to_str().unwrap()).unwrap(),
            client: String::new(),
            reason: String::new(),
        };
        let path = root.join(".env");
        let ignore = root.join(".gitignore");
        assert!(req.hint().contains("Риск"));
        fs::write(&ignore, "/.env\n").unwrap();
        assert!(!req.hint().contains("Риск"));
        assert!(!req.exists().unwrap());
        req.save("synthetic-Тест", false).unwrap();
        assert!(req.exists().unwrap());
        assert_eq!(req.save("new", false), Err("overwrite_required"));
        assert_eq!(
            files::commit(&path, Some("stale"), "changed"),
            Err("file_changed")
        );
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("synthetic-Тест")
        );
        req.save("new", true).unwrap();
        assert!(fs::read_to_string(&path).unwrap().trim() == "TOKEN=new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let linked = root.join("link");
            fs::hard_link(&path, &linked).unwrap();
            assert_eq!(req.save("x", true), Err("unsafe_permissions"));
            fs::remove_file(linked).unwrap();
            fs::remove_file(&path).unwrap();
            symlink(&ignore, &path).unwrap();
            assert!(req.save("x", true).is_err());
        }
        fs::remove_file(path).unwrap();
        fs::remove_file(ignore).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests;
