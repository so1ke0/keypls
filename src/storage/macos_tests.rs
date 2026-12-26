//! Only run under tests/macos-keychain.sh on a disposable macOS runner.
use super::*;
use std::{
    env,
    io::Write,
    process::{Command, Stdio},
};
use zeroize::Zeroizing;

fn check_mcp(req: &Request, present: bool, markers: &[&str]) {
    let wire = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":{"name":"KeyPls CI","version":"1"},"capabilities":{}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"has_secret","arguments":{"name":req.name,"storage":SYSTEM}}}),
    ].map(|v|format!("{v}\n")).concat();
    assert!(markers.iter().all(|s| !wire.contains(s)));
    let mut child = Command::new(env::var_os("KEYPLS_RELEASE_BIN").unwrap())
        .arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(wire.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    for bytes in [&out.stdout, &out.stderr] {
        assert!(
            markers
                .iter()
                .all(|s| !bytes.windows(s.len()).any(|b| b == s.as_bytes())),
            "Sensitive test data in a process stream"
        );
    }
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "Unexpected exit or diagnostics"
    );
    let mut lines = std::str::from_utf8(&out.stdout)
        .expect("MCP must be UTF-8")
        .lines();
    let init: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert!(init["id"] == 1 && init["result"]["serverInfo"]["name"] == "keypls");
    let reply: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let mut expected = req.result();
    expected["exists"] = present.into();
    assert!(
        reply
            == json!({"id":2,"jsonrpc":"2.0","result":{
                "content":[{"type":"text","text":expected.to_string()}],
                "structuredContent":expected,"isError":false
            }}),
        "Unexpected has_secret response"
    );
    assert!(lines.next().is_none());
}

#[test]
#[ignore = "requires the temporary macOS keychain and packaged app"]
fn keychain_round_trip() {
    assert!(env::var("GITHUB_ACTIONS").as_deref() == Ok("true"));
    let keychain = PathBuf::from(env::var_os("KEYPLS_TEMP_KEYCHAIN").unwrap());
    let default = Command::new("/usr/bin/security")
        .args(["default-keychain", "-d", "user"])
        .output()
        .unwrap();
    assert!(default.status.success());
    let path = std::str::from_utf8(&default.stdout)
        .unwrap()
        .trim()
        .trim_matches('"');
    assert_eq!(
        Path::new(path).canonicalize().unwrap(),
        keychain.canonicalize().unwrap()
    );
    let req = Request {
        name: format!("KEYPLS_CI_{}", std::process::id()),
        project: env::temp_dir(),
        mode: SYSTEM,
        client: "KeyPls CI".into(),
        reason: "Integration".into(),
    };
    let first = Zeroizing::new(format!("synthetic-{}-первая", std::process::id()));
    let second = Zeroizing::new(format!("synthetic-{}-вторая", std::process::id()));
    let markers = [first.as_str(), second.as_str()];
    let item = entry(&req.name).unwrap();
    let read_is = |s: &str| {
        let bytes = Zeroizing::new(
            item.get_secret()
                .unwrap_or_else(|_| panic!("Keychain read failed")),
        );
        assert!(bytes.as_slice() == s.as_bytes(), "Stored bytes differ");
    };
    let delete = || {
        assert!(item.delete_credential().is_ok());
        assert!(!req.exists().unwrap());
    };
    assert!(!req.exists().unwrap());
    check_mcp(&req, false, &markers);
    // Check unmodified creation semantics and the default item ACL.
    req.save(&first, false).unwrap();
    assert!(req.exists().unwrap());
    // Confirm the expected service/account on the temporary keychain only.
    // No -w or -g, so security does not request the stored value.
    let lookup = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "KeyPls", "-a", &req.name])
        .arg(&keychain)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(
        lookup.success(),
        "KeyPls item missing in the temporary keychain"
    );
    read_is(&first);
    assert_eq!(req.save(&second, false), Err("overwrite_required"));
    read_is(&first);
    req.save(&second, true).unwrap();
    read_is(&second);
    delete();

    // Give the separately signed .app and test process access to ONE empty
    // fixture. Only Request::save writes the markers, never shell arguments.
    let seed = Command::new("/usr/bin/security")
        .args([
            "add-generic-password",
            "-s",
            "KeyPls",
            "-a",
            &req.name,
            "-w",
            "",
            "-T",
        ])
        .arg(env::current_exe().unwrap())
        .arg("-T")
        .arg(env::var_os("KEYPLS_RELEASE_BIN").unwrap())
        .arg(&keychain)
        .output()
        .unwrap();
    assert!(
        seed.status.success(),
        "Cannot create the shared Keychain fixture"
    );
    for s in markers {
        req.save(s, true).unwrap();
        read_is(s);
        check_mcp(&req, true, &markers);
    }
    delete();
    check_mcp(&req, false, &markers);
    std::fs::write(keychain.with_file_name("checked"), b"ok").unwrap();
}
