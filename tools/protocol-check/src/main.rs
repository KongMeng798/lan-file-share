//! Stdio host for the independent LAN/1 wire acceptance test. Not shipped.
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use lan_file_share::Engine;
use serde_json::{Value, json};

fn main() -> Result<()> {
    let data = std::env::args_os().nth(1).context("test state directory")?;
    let engine = Engine::open(PathBuf::from(data))?;
    let mut out = io::stdout().lock();
    writeln!(out, "{{\"ready\":true}}")?;
    out.flush()?;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let command = request["command"].as_str().context("command")?;
        let result = if command == "snapshot" {
            engine.snapshot()
        } else {
            match engine.command(command, request["args"].clone()) {
                Ok(value) => value,
                Err(error) => json!({"ok":false,"error":error.to_string()}),
            }
        };
        writeln!(out, "{result}")?;
        out.flush()?;
    }
    Ok(())
}
