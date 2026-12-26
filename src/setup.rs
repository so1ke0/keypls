use crate::{Res, files};
use serde_json::{Value, json, value::RawValue};
use std::{collections::BTreeMap, env, fs, path::PathBuf};
use toml_edit::{Array, DocumentMut, Item, Table, value};
use zeroize::Zeroizing;

const BAD: &str = "Не удалось разобрать настройки";
const CONFLICT: &str = "Имя keypls уже занято";
pub struct Client {
    pub title: &'static str,
    pub path: PathBuf,
    pub detected: bool,
}
fn command(name: &str) -> bool {
    env::var_os("PATH").is_some_and(|p| {
        env::split_paths(&p).any(|d| {
            #[cfg(unix)]
            {
                d.join(name).is_file()
            }
            #[cfg(windows)]
            ["exe", "cmd", "ps1"]
                .iter()
                .any(|ext| d.join(format!("{name}.{ext}")).is_file())
        })
    })
}
fn directory(var: &str) -> Option<PathBuf> {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
pub fn clients() -> Res<[Client; 3]> {
    let home = directory(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .ok_or("Нет домашней папки")?;
    let installed = |name: &str| -> bool {
        #[cfg(target_os = "macos")]
        if [PathBuf::from("/Applications"), home.join("Applications")]
            .iter()
            .any(|d| d.join(format!("{name}.app")).is_dir())
        {
            return true;
        }
        let key = name.to_ascii_lowercase();
        let local = home.join(".local/bin").join(&key);
        command(&key)
            || local.is_file()
            || local.with_extension("exe").is_file()
            || (cfg!(target_os = "linux")
                && [
                    home.join(".local/share/applications"),
                    PathBuf::from("/usr/share/applications"),
                ]
                .iter()
                .any(|d| d.join(format!("{key}.desktop")).is_file()))
    };
    let codex = directory("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
    let claude = directory("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
    let config = if directory("CLAUDE_CONFIG_DIR").is_some() {
        claude.join(".claude.json")
    } else {
        home.join(".claude.json")
    };
    let cursor = home.join(".cursor");
    Ok([
        Client {
            title: "Codex",
            detected: codex.is_dir()
                || installed("Codex")
                || cfg!(windows)
                    && directory("LOCALAPPDATA")
                        .is_some_and(|p| p.join(r"Packages\OpenAI.Codex_2p2nqsd0c76g0").is_dir()),
            path: codex.join("config.toml"),
        },
        Client {
            title: "Claude Code",
            detected: claude.is_dir() || config.exists() || installed("Claude"),
            path: config,
        },
        Client {
            title: "Cursor",
            detected: cursor.is_dir()
                || installed("Cursor")
                || cfg!(windows)
                    && directory("LOCALAPPDATA")
                        .is_some_and(|p| p.join(r"Programs\cursor\Cursor.exe").exists()),
            path: cursor.join("mcp.json"),
        },
    ])
}
pub fn exe() -> Res<String> {
    let path = env::current_exe().map_err(|_| BAD)?;
    Ok(path
        .to_str()
        .ok_or(BAD)?
        .trim_start_matches(r"\\?\")
        .to_owned())
}
pub fn manual(exe: &str) -> String {
    json!({"mcpServers":{"keypls":{"type":"stdio","command":exe,"args":["--mcp"]}}}).to_string()
}
pub fn install(client: &Client, exe: &str) -> Res<()> {
    let path = &client.path;
    fs::create_dir_all(path.parent().ok_or(BAD)?).map_err(|_| "Нет доступа к папке")?;
    let old = files::read(path)?;
    let before = old.as_ref().map(|s| s.as_str());
    let text = before.unwrap_or("");
    let bom = if text.starts_with('\u{feff}') {
        "\u{feff}"
    } else {
        ""
    };
    let src = &text[bom.len()..];
    let result = if path.extension() == Some("toml".as_ref()) {
        toml(src, exe)?
    } else {
        json_config(src, exe)?
    };
    if let Some(mut new) = result {
        if !bom.is_empty() {
            new.insert_str(0, bom)
        }
        files::commit(path, before, &new)?;
    }
    Ok(())
}

type Update = Res<Option<Zeroizing<String>>>;
// Only the previous Windows executable registered with our single stdio argument.
fn legacy(command: &str) -> bool {
    command
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|n| n.eq_ignore_ascii_case("SecretPrompt.exe"))
}
fn toml(src: &str, exe: &str) -> Update {
    let mut doc = src.parse::<DocumentMut>().map_err(|_| BAD)?;
    if !doc.contains_key("mcp_servers") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["mcp_servers"] = Item::Table(t);
    }
    let servers = doc["mcp_servers"].as_table_mut().ok_or(BAD)?;
    if let Some(server) = servers.get_mut("keypls") {
        if server
            .get("args")
            .and_then(Item::as_array)
            .is_some_and(|a| {
                a.len() == 1 && a.get(0).and_then(toml_edit::Value::as_str) == Some("--mcp")
            })
        {
            let old = server
                .get("command")
                .and_then(Item::as_str)
                .ok_or(CONFLICT)?;
            if old == exe {
                return Ok(None);
            }
            if legacy(old) && server.get("url").is_none() {
                server["command"] = value(exe);
                return Ok(Some(Zeroizing::new(doc.to_string())));
            }
        }
        return Err(CONFLICT);
    }
    let mut item = Table::new();
    item["command"] = value(exe);
    let mut args = Array::new();
    args.push("--mcp");
    item["args"] = value(args);
    servers["keypls"] = Item::Table(item);
    let text = Zeroizing::new(doc.to_string());
    text.parse::<DocumentMut>().map_err(|_| BAD)?;
    Ok(Some(text))
}

// Insert a member at an object boundary. Keep existing JSON bytes, including numbers,
// whitespace and unrelated nested settings, intact.
fn json_config(src: &str, exe: &str) -> Update {
    type Obj<'a> = BTreeMap<String, &'a RawValue>;
    let src = if src.trim().is_empty() { "{}" } else { src };
    let root: Obj = serde_json::from_str(src).map_err(|_| BAD)?;
    let entry = json!({"type":"stdio","command":exe,"args":["--mcp"]});
    let (obj, empty, member) = if let Some(raw) = root.get("mcpServers") {
        let obj = raw.get();
        let servers: Obj = serde_json::from_str(obj).map_err(|_| BAD)?;
        if let Some(v) = servers.get("keypls") {
            let old: Value = serde_json::from_str(v.get()).map_err(|_| BAD)?;
            if old["args"] == entry["args"] && old.get("type").is_none_or(|t| t == "stdio") {
                if old["command"] == exe {
                    return Ok(None);
                }
                if old["command"].as_str().is_some_and(legacy) && old.get("url").is_none() {
                    let obj: Obj = serde_json::from_str(v.get()).map_err(|_| BAD)?;
                    let cmd = obj["command"].get();
                    let offset = cmd.as_ptr() as usize - src.as_ptr() as usize;
                    let mut new =
                        Zeroizing::new(String::with_capacity(src.len() + exe.len() * 6 + 4));
                    new.push_str(&src[..offset]);
                    new.push_str(&json!(exe).to_string());
                    new.push_str(&src[offset + cmd.len()..]);
                    return Ok(Some(new));
                }
            }
            return Err(CONFLICT);
        }
        (obj, servers.is_empty(), format!("\"keypls\": {entry}"))
    } else {
        (
            src.trim(),
            root.is_empty(),
            format!("\"mcpServers\": {{\"keypls\": {entry}}}"),
        )
    };
    let pos = obj.as_ptr() as usize - src.as_ptr() as usize + 1;
    let mut new = Zeroizing::new(String::with_capacity(src.len() + member.len() + 8));
    new.push_str(&src[..pos]);
    new.push_str("\n  ");
    new.push_str(&member);
    if !empty {
        new.push(',')
    } else {
        new.push('\n')
    }
    new.push_str(&src[pos..]);
    serde_json::from_str::<Obj>(&new).map_err(|_| BAD)?;
    Ok(Some(new))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_and_conflicts() {
        let exe = r"C:\Tools\keypls.exe";
        let prev = r"C:\Old\SecretPrompt.exe";
        let t = format!(
            "# keep\n[mcp_servers.keypls]\ncommand='{prev}'\nargs=['--mcp']\nenabled=false\n"
        );
        let new = toml(&t, exe).unwrap().unwrap();
        assert!(
            new.contains("# keep")
                && new.contains("enabled=false")
                && toml(&new, exe).unwrap().is_none()
        );
        let j=json!({"mcpServers":{"keypls":{"command":prev,"args":["--mcp"],"env":{"MODE":"a"}}},"theme":1}).to_string();
        let new = json_config(&j, exe).unwrap().unwrap();
        assert_eq!(
            new.as_str(),
            j.replace(&json!(prev).to_string(), &json!(exe).to_string())
        );
        assert!(json_config(&j.replace("--mcp", "--other"), exe).is_err());
        assert!(toml(&t.replace(prev, "external"), exe).is_err());
    }
    #[test]
    fn merge() {
        let exe = r"C:\Тест папка\keypls.exe";
        let t = toml("# hello\n[mcp_servers.other]\ncommand='x'\n", exe)
            .unwrap()
            .unwrap();
        assert!(t.contains("# hello") && t.contains("mcp_servers.other"));
        assert!(toml(&t, exe).unwrap().is_none());
        let s = r#" {"a":1234567890123456789012,"mcpServers":{"other":{}}} "#;
        let j = json_config(s, exe).unwrap().unwrap();
        assert!(j.contains("1234567890123456789012") && j.contains("other"));
        assert!(json_config(&j, exe).unwrap().is_none());
        assert!(json_config(&j, "other").is_err());
        assert!(json_config("{broken", exe).is_err());
        assert!(toml("bad = [", exe).is_err());
    }
}
