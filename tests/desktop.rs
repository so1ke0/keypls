//! Opt-in runner test. No system keyboard input, access to the clipboard or
//! screenshots of the runner's desktop. Capture uses a separate eframe build.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

struct Session {
    child: Child,
    lines: Receiver<String>,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn file(var: &str) -> PathBuf {
    PathBuf::from(env::var_os(var).expect("Missing desktop test configuration"))
}

impl Session {
    fn start(home: &Path, screenshot: Option<&Path>, server: bool) -> Self {
        let mut cmd = if let Some(path) = screenshot {
            let mut capture = Command::new(file("KEYPLS_CAPTURE_BIN"));
            capture.env("EFRAME_SCREENSHOT_TO", path);
            capture
        } else {
            let mut release = Command::new(file("KEYPLS_RELEASE_BIN"));
            release.env_remove("EFRAME_SCREENSHOT_TO");
            release
        };
        if server {
            cmd.arg("--mcp");
        }
        let mut child = cmd
            .current_dir(home)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("CODEX_HOME", home.join(".codex"))
            .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, lines) = mpsc::channel();
        let stream = child.stdout.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut session = Self { child, lines };
        if server {
            session.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"KeyPls CI","version":"1"}
            }}));
            assert!(session.receive(1)["serverInfo"]["name"] == "keypls");
            session.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        }
        session
    }
    fn send(&mut self, msg: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{msg}").unwrap();
    }
    fn receive(&self, id: u32) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(10))
            .expect("No MCP reply");
        let msg: Value = serde_json::from_str(&line).unwrap();
        assert!(
            msg["id"] == id && msg.get("result").is_some(),
            "Unexpected MCP reply"
        );
        msg["result"].clone()
    }
    fn ask(&mut self, id: u32, home: &Path) {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
            "name":"request_secret","arguments":{"name":"DEMO_API_KEY","reason":"Авторизация локального приложения",
                "project_path":home,"preferred_storage":"dotenv"}
        }}));
    }
    fn wait(&mut self) {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "Window process failed");
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "Window did not close"
            );
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            matches!(
                self.lines.recv_timeout(Duration::from_secs(2)),
                Err(RecvTimeoutError::Disconnected)
            ),
            "Unexpected MCP output after closing"
        );
    }
}

fn check_png(path: &Path) {
    let img = image::open(path).expect("Expected window PNG").to_rgb8();
    assert!(img.width() >= 300 && img.height() >= 240);
    let mut pixels = img.pixels();
    let sample = pixels.next().unwrap();
    assert!(
        pixels
            .filter(|p| p.0.iter().zip(sample.0).any(|(a, b)| a.abs_diff(b) > 50))
            .take(1000)
            .count()
            == 1000,
        "Blank window capture"
    );
}

#[test]
#[ignore = "requires an interactive session and a separate screenshot build"]
fn windows_and_cancellation() {
    if env::var_os("KEYPLS_CAPTURE_BIN").is_none() {
        eprintln!("Skipping capture test outside the dedicated desktop job");
        return;
    }
    let home = env::temp_dir().join(format!("KeyPls проект {}", std::process::id()));
    fs::create_dir(&home).unwrap();
    for dir in [".codex", ".cursor", ".claude"] {
        fs::create_dir(home.join(dir)).unwrap();
    }
    let shots = file("KEYPLS_SNAPSHOTS");
    fs::create_dir_all(&shots).unwrap();
    for (name, server) in [("setup.png", false), ("request.png", true)] {
        let png = shots.join(name);
        if png.exists() {
            fs::remove_file(&png).unwrap();
        }
        let mut capture = Session::start(&home, Some(&png), server);
        if server {
            capture.ask(2, &home);
        }
        capture.wait();
        check_png(&png);
    }

    // Exercise the actual packaged executable, never the screenshot build.
    let mut app = Session::start(&home, None, true);
    let mut id = 10;
    for round in 0..2 {
        let start = Instant::now();
        loop {
            id += 1;
            app.ask(id, &home);
            match app.lines.recv_timeout(Duration::from_secs(2)) {
                Err(RecvTimeoutError::Timeout) => break,
                Ok(line) => {
                    // Closing the previous viewport is asynchronous.
                    let reply: Value = serde_json::from_str(&line).unwrap();
                    assert!(
                        round == 1
                            && reply["id"] == id
                            && reply["result"]["structuredContent"]["error"] == "prompt_busy",
                        "Expected an open request"
                    );
                    assert!(
                        start.elapsed() < Duration::from_secs(10),
                        "Previous prompt did not close"
                    );
                    thread::sleep(Duration::from_millis(100));
                }
                Err(_) => panic!("Server exited during request"),
            }
        }
        app.send(json!({"jsonrpc":"2.0","id":1000+id,"method":"ping"}));
        assert_eq!(app.receive(1000 + id), json!({}));
        if round == 0 {
            app.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}}));
        }
    }
    drop(app.child.stdin.take());
    app.wait();
    assert!(
        !home.join(".env").exists(),
        "A cancelled request wrote a file"
    );
    // The OS can create preferences beside the empty client folders.
    fs::remove_dir_all(&home).unwrap();
}
