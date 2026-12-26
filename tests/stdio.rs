//! Portable protocol checks plus an opt-in test for the Windows desktop.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
};
fn process() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_keypls"));
    cmd.arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

#[test]
fn protocol() {
    let dir = std::env::temp_dir().join(format!("KeyPls протокол {}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut cmd = process();
    cmd.env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent-keypls");
    let child = cmd.spawn().unwrap();
    let mut sandbox = Sandbox(child, dir);
    let mut input = sandbox.0.stdin.take().unwrap();
    let mut reader = BufReader::new(sandbox.0.stdout.take().unwrap());
    let marker = format!("synthetic-only-{}", std::process::id());
    fs::write(sandbox.1.join(".env"), format!("KEY={marker}")).unwrap();
    let mut call = |method: &str, p: Value| {
        let line = json!({"id":1,"jsonrpc":"2.0","method":method,"params":p}).to_string();
        assert!(!line.contains(&marker));
        writeln!(input, "{line}").unwrap();
        let mut answer = String::new();
        reader.read_line(&mut answer).unwrap();
        assert!(!answer.contains(&marker));
        serde_json::from_str::<Value>(&answer).unwrap()
    };
    let init = call(
        "initialize",
        json!({"protocolVersion":"2025-11-25","clientInfo":{"name":"Тест"}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "keypls");
    let list = call("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["name"], "request_secret");
    assert_eq!(tools[1]["name"], "has_secret");
    #[cfg(windows)]
    let expected = json!(["windows_credential_manager", "user_environment", "dotenv"]);
    #[cfg(target_os = "macos")]
    let expected = json!(["macos_keychain", "dotenv"]);
    #[cfg(target_os = "linux")]
    let expected = json!(["linux_secret_service", "dotenv"]);
    for (t, key) in tools.iter().zip(["preferred_storage", "storage"]) {
        assert_eq!(t["inputSchema"]["properties"][key]["enum"], expected)
    }
    let check = json!({"name":"has_secret","arguments":{"name":"KEY","storage":"dotenv","project_path":sandbox.1}});
    assert_eq!(
        call("tools/call", check.clone())["result"]["structuredContent"]["exists"],
        true
    );
    let mut bad = check;
    bad["arguments"]["value"] = "".into();
    assert_eq!(call("tools/call", bad)["error"]["code"], -32602);
    assert_eq!(
        call("tools/call", json!({"name":"get_secret"}))["error"]["code"],
        -32602
    );
    #[cfg(target_os = "linux")]
    {
        let req = json!({"name":"request_secret","arguments":{"name":"KEY","preferred_storage":"dotenv","project_path":sandbox.1,"reason":"test"}});
        assert_eq!(
            call("tools/call", req)["result"]["structuredContent"]["error"],
            "gui_unavailable"
        );
        let check = json!({"name":"has_secret","arguments":{"name":"KEY","storage":"linux_secret_service"}});
        assert_eq!(
            call("tools/call", check)["result"]["structuredContent"]["error"],
            "secret_service_unavailable"
        );
    }
    drop(input);
    assert!(sandbox.0.wait().unwrap().success());
    use std::io::Read;
    let mut err = vec![];
    sandbox
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut err)
        .unwrap();
    assert!(err.is_empty());
}
struct Sandbox(Child, PathBuf);
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = fs::remove_file(self.1.join(".env"));
        let _ = fs::remove_dir(&self.1);
    }
}

#[cfg(windows)]
mod interactive {
    use super::*;
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{Foundation::*, UI::WindowsAndMessaging::*},
        core::{PCWSTR, w},
    };
    fn prompt(pid: u32) -> HWND {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            let mut after = None;
            unsafe {
                while let Ok(h) =
                    FindWindowExW(None, after, PCWSTR::null(), w!("KeyPls · Запрос секрета"))
                {
                    let mut owner = 0;
                    GetWindowThreadProcessId(h, Some(&mut owner));
                    if owner == pid && IsWindowVisible(h).as_bool() {
                        return h;
                    }
                    after = Some(h);
                }
            }
            thread::sleep(Duration::from_millis(30));
        }
        panic!("prompt did not appear")
    }
    #[test]
    #[ignore = "opens a native window on the interactive desktop"]
    fn native_dotenv() {
        let dir = std::env::temp_dir().join(format!("KeyPls проверка {}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_keypls"))
            .arg("--mcp")
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut sandbox = Sandbox(child, dir);
        let mut stdin = sandbox.0.stdin.take().unwrap();
        let (tx, rx) = mpsc::channel();
        let stdout = sandbox.0.stdout.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let synthetic = format!("78421{}09", sandbox.0.id());
        let mut send = |msg: Value| {
            let s = msg.to_string();
            assert!(!s.contains(&synthetic));
            writeln!(stdin, "{s}").unwrap();
            stdin.flush().unwrap();
        };
        let receive = |id: u32| {
            let s = rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("no reply to request {id}"));
            assert!(!s.contains(&synthetic));
            let v: Value = serde_json::from_str(&s).unwrap();
            assert!(v["id"] == id && v.get("error").is_none());
            v["result"].clone()
        };
        send(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":{"name":"KeyPls smoke test","version":"1"},"capabilities":{}}}),
        );
        assert!(receive(1)["capabilities"]["tools"].is_object());
        send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        send(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"request_secret","arguments":{"name":"TEST_TOKEN","project_path":sandbox.1,"reason":"Проверка записи во временный файл","preferred_storage":"dotenv"}}}),
        );
        let h = prompt(sandbox.0.id());
        thread::sleep(Duration::from_millis(450));
        unsafe {
            for digit in synthetic.bytes() {
                let key = WPARAM(digit as usize);
                PostMessageW(Some(h), WM_KEYDOWN, key, LPARAM(1)).unwrap();
                thread::sleep(Duration::from_millis(50));
                PostMessageW(Some(h), WM_KEYUP, key, LPARAM(0xc0000001)).unwrap();
            }
            PostMessageW(Some(h), WM_KEYDOWN, WPARAM(13), LPARAM(0x1c0001)).unwrap();
        }
        let result = receive(2);
        assert!(result["structuredContent"]["success"] == true);
        assert!(result["structuredContent"]["storage"] == "dotenv");
        assert!(
            fs::read_to_string(sandbox.1.join(".env"))
                .unwrap()
                .trim_end()
                == format!("TEST_TOKEN={synthetic}")
        );
        send(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"has_secret","arguments":{"name":"TEST_TOKEN","project_path":sandbox.1,"storage":"dotenv"}}}),
        );
        assert!(receive(3)["structuredContent"]["exists"] == true);
        send(
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"request_secret","arguments":{"name":"TEST_TOKEN","project_path":sandbox.1,"reason":"confirm cancel","preferred_storage":"dotenv"}}}),
        );
        let h = prompt(sandbox.0.id());
        unsafe {
            PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
        }
        assert_eq!(receive(4)["structuredContent"]["cancelled"], true);
        drop(stdin);
        let mut stderr = String::new();
        use std::io::Read;
        sandbox
            .0
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert!(stderr.is_empty() && sandbox.0.wait().unwrap().success());
    }
}
