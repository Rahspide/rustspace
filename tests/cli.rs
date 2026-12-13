//! `--help`, `--version` and unknown-command behavior of the binary.

use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_rustspace")
}

fn stdout(args: &[&str]) -> (bool, String) {
    let out = Command::new(binary())
        .args(args)
        .output()
        .expect("spawn rustspace");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn help_lists_every_command() {
    for flag in ["--help", "-h"] {
        let (ok, text) = stdout(&[flag]);
        assert!(ok, "{flag} must exit 0");
        for command in [
            "init",
            "index",
            "search",
            "serve",
            "serve-mcp",
            "serve-dashboard",
            "metrics",
            "evolution",
            "evolve",
        ] {
            assert!(
                text.contains(command),
                "{flag} output must mention {command}"
            );
        }
    }
}

#[test]
fn subcommand_help_shows_its_flags() {
    let (ok, text) = stdout(&["index", "--help"]);
    assert!(ok, "index --help must exit 0");
    assert!(text.contains("--quiet"), "index --help must list --quiet");
}

#[test]
fn version_prints_package_version() {
    let expected = concat!("rustspace ", env!("CARGO_PKG_VERSION"));
    for flag in ["--version", "-V"] {
        let (ok, text) = stdout(&[flag]);
        assert!(ok, "{flag} must exit 0");
        assert_eq!(text.trim(), expected);
    }
}

#[test]
fn unknown_command_fails_with_hint() {
    let out = Command::new(binary())
        .arg("bogus")
        .output()
        .expect("spawn rustspace");
    assert!(!out.status.success(), "unknown command must exit nonzero");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown command bogus"),
        "stderr must name the command: {stderr}"
    );
}
