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

#[test]
fn documents_smooth_wifi_defaults() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_ubcast")).arg("--help").output()?;

    let help = String::from_utf8(output.stdout)?;
    assert!(output.status.success());
    assert!(help.contains("--resolution <RESOLUTION>"));
    assert!(help.contains("[default: 720p]"));
    assert!(help.contains("[default: 30]"));
    assert!(help.contains("--arate <ARATE>"));
    assert!(help.contains("[default: 96]"));
    Ok(())
}

#[test]
fn accepts_custom_media_bitrates() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_ubcast"))
        .args(["--vrate", "6000", "--arate", "128", "--version"])
        .output()?;

    assert!(output.status.success());
    Ok(())
}

#[test]
fn accepts_no_pin_mode() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_ubcast")).args(["--no-pin", "--version"]).output()?;

    assert!(output.status.success());
    Ok(())
}
