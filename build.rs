use std::env;
use std::error::Error;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::Command;

fn main() -> Result<(), Box<dyn Error>> {
    for path in ["build.rs", "Cargo.toml", "Cargo.lock", "src", "assets", "docs/ubcast.svg"] {
        println!("cargo:rerun-if-changed={path}");
    }

    let date = Command::new("date")
        .env("LC_ALL", "C")
        .args(["-u", "+%y%m%d%H%M"])
        .output()?;
    if !date.status.success() {
        return Err(io::Error::other("Could not read the build time from date").into());
    }
    let timestamp = String::from_utf8(date.stdout)?;
    let timestamp = timestamp.trim();
    if timestamp.len() != 10 || !timestamp.bytes().all(|digit| digit.is_ascii_digit()) {
        return Err(io::Error::other("date did not return a ten-digit build timestamp").into());
    }

    let version = format!("{}-{timestamp}", env::var("CARGO_PKG_VERSION")?);
    let output = PathBuf::from(env::var_os("OUT_DIR")
        .ok_or_else(|| io::Error::other("Cargo did not set OUT_DIR"))?);
    let viewer = fs::read_to_string("assets/viewer.html")?.replace("{{VERSION}}", &version);
    fs::write(output.join("viewer.html"), viewer)?;

    println!("cargo:rustc-env=UBCAST_BUILD_VERSION={version}");
    Ok(())
}
