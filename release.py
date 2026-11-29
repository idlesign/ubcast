"""Build a Linux archive and optionally publish it to GitHub."""

import argparse
import logging
import subprocess
import tarfile
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parent
TARGET_DIR = ROOT / "target"
logger = logging.getLogger(__name__)

def run_command(*args: str, capture: bool = False) -> str:
    """Run a command from the project root, optionally collecting its output."""
    result = subprocess.run(args, cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE if capture else None)
    return result.stdout or ""

def get_clean_commit() -> str:
    """Read HEAD only when the working tree has no pending changes."""
    commit = run_command("git", "rev-parse", "HEAD", capture=True).strip()

    if run_command("git", "status", "--porcelain", "--untracked-files=normal", capture=True):
        raise ValueError("Commit all changes before publishing.")

    return commit

def build_archive(name: str, version: str) -> Path:
    """Build and package the native Linux executable."""
    target = run_command("rustc", "--print", "host-tuple", capture=True).strip()

    if "-linux-" not in target:
        raise ValueError("Build release archives on Linux.")

    run_command("cargo", "build", "--locked", "--release", "--bin", name, "--target", target, "--target-dir", f"{TARGET_DIR}")
    executable = TARGET_DIR / target / "release" / name
    archive = TARGET_DIR / f"{name}-{version}-{target}.tar.gz"

    with TemporaryDirectory(dir=TARGET_DIR) as directory:
        staged = Path(directory) / archive.name

        with tarfile.open(staged, "w:gz") as package:
            package.add(executable, arcname=name)
            package.add(ROOT / "LICENSE", arcname="LICENSE")
            package.add(ROOT / "INSTALL.md", arcname="INSTALL.md")

        staged.replace(archive)

    return archive

def publish_archive(archive: Path, *, repository: str, name: str, version: str, commit: str) -> None:
    """Create a new remote tag and publish the archive for that tag."""
    github_prefix = "https://github.com/"

    if not repository.startswith(github_prefix):
        raise ValueError("Set a GitHub repository URL in Cargo.toml before publishing.")

    slug = repository.removeprefix(github_prefix)
    tag = f"v{version}"
    run_command(
        "gh", "api", "--hostname", "github.com", "--method", "POST", f"repos/{slug}/git/refs",
        "--raw-field", f"ref=refs/tags/{tag}", "--raw-field", f"sha={commit}", "--silent",
    )
    run_command(
        "gh", "release", "create", tag, f"{archive.relative_to(ROOT)}", "--repo", f"github.com/{slug}",
        "--verify-tag", "--title", f"{name} {version}", "--generate-notes",
    )

def main() -> int:
    """Build the archive and publish it only if requested."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--publish", action="store_true", help="Create the GitHub tag and publish the release.")
    options = parser.parse_args()
    logging.basicConfig(format="%(levelname)s: %(message)s")

    try:
        commit = get_clean_commit() if options.publish else None
        package = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]
        name, version = package["name"], package["version"]
        archive = build_archive(name, version)

        if commit is None:
            print(archive)
            return 0

        if get_clean_commit() != commit:
            raise ValueError("HEAD changed during the build; do not publish this archive.")

        publish_archive(archive, repository=package["repository"], name=name, version=version, commit=commit)

    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        logger.error("%s", error)
        return 1

    return 0

if __name__ == "__main__":
    raise SystemExit(main())
