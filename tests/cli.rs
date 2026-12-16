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

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ss-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn evolve_auto_runs_the_whole_pass_on_empty_stores() {
    let dir = scratch("auto-empty");
    let out = Command::new(binary())
        .args(["evolve", "--auto"])
        .env("HOME", &dir)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("RUSTSPACE_LEGACY_STORE", dir.join("skillrouter.db"))
        .env("RUSTSPACE_LLM_URL", "")
        .output()
        .expect("spawn rustspace");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout: {stdout}\nstderr: {stderr}");
    let steps = [
        "evolve retry:",
        "evolve intake:",
        "evolve drain:",
        "evolve --admit: selected=0 admitted=0 refused=0",
        "evolve --apply: nothing staged",
    ];
    let mut cursor = 0;
    for step in steps {
        let found = stdout[cursor..].find(step).unwrap_or_else(|| {
            panic!("missing step `{step}` in order after {cursor}:\n{stdout}\n{stderr}")
        });
        cursor += found + step.len();
    }
    // The second authoring drain follows admission, so the first drain line
    // must appear twice.
    assert_eq!(stdout.matches("evolve drain:").count(), 2, "{stdout}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn evolve_rejects_watch_without_auto_and_auto_mixing() {
    for (args, needle) in [
        (&["evolve", "--watch"][..], "--watch requires --auto"),
        (
            &["evolve", "--auto", "--drain"][..],
            "--auto cannot be combined",
        ),
        (
            &["evolve", "--auto", "--apply", "all"][..],
            "--auto cannot be combined",
        ),
        (
            &["evolve", "--auto", "--admit", "all"][..],
            "--auto cannot be combined",
        ),
        (
            &["evolve", "--auto", "--source-validated"][..],
            "--source-validated only applies to --admit",
        ),
    ] {
        let out = Command::new(binary()).args(args).output().expect("spawn");
        assert!(!out.status.success(), "{args:?} must fail");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(needle), "{args:?}: {stderr}");
    }
}
