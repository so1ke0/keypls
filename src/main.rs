#![windows_subsystem = "windows"]
mod dotenv;
mod files;
mod mcp;
mod setup;
mod storage;
mod ui;
#[cfg(windows)]
mod win;
type Res<T> = Result<T, &'static str>;
#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    let mut data = Vec::with_capacity(s.len() + 1);
    data.extend(s.encode_utf16());
    data.push(0);
    data
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        None => ui::setup(),
        Some(a) if a == "--mcp" && args.next().is_none() => mcp::run(),
        _ => std::process::exit(2),
    }
}
