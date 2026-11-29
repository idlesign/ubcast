use std::process::Command;

use anyhow::{Context, Result};

#[test]
fn documents_the_default_viewer_port() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_ubcast")).arg("--help").output()?;

    let help = String::from_utf8(output.stdout)?;
    let port = help.lines().find(|line| line.contains("--port <PORT>"))
        .context("Missing --port in CLI help")?;

    assert!(output.status.success());
    assert!(port.contains("[default: 8081]"));
    Ok(())
}
