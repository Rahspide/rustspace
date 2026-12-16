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

#[test]
fn evolve_auto_exits_nonzero_when_a_step_fails_and_reports_failed_actions() {
    let dir = scratch("auto-failure");
    let run = || {
        Command::new(binary())
            .args(["evolve", "--auto"])
            .env("HOME", &dir)
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("RUSTSPACE_LEGACY_STORE", dir.join("skillrouter.db"))
            .env("RUSTSPACE_LLM_URL", "")
            .output()
            .expect("spawn rustspace")
    };
    let first = run();
    assert!(
        first.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );

    // A stale report row with no model endpoint fails the retry step.
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    store
        .execute(
            "INSERT INTO execution_analyses (task_id, timestamp, analyzed_by, analyzed_at)
             VALUES ('task_stale', '2026-01-01T00:00:00', 'report_task_result',
                     '2026-01-01T00:00:00')",
            [],
        )
        .unwrap();
    drop(store);
    let failed = run();
    let stdout = String::from_utf8_lossy(&failed.stdout);
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        !failed.status.success(),
        "a failed step must exit nonzero: {stdout}"
    );
    assert!(stdout.contains("failed=1"), "{stdout}");
    assert!(
        stderr.contains("evolve --auto: 1 step(s) failed"),
        "{stderr}"
    );

    // A failed action from an earlier pass is shown, not retried by --auto.
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    store
        .execute(
            "DELETE FROM execution_analyses WHERE task_id = 'task_stale'",
            [],
        )
        .unwrap();
    drop(store);
    let evidence = rusqlite::Connection::open(dir.join("evidence.db")).unwrap();
    evidence
        .execute(
            "INSERT INTO evolution_actions
                (action_id, decision_id, trigger_job_id, authoring_id, validation_id,
                 action_type, commit_status, staging_dir, active_target_dir, created_at)
             VALUES ('act_failed', 'dec_1', 'job_1', 'auth_1', 'val_1', 'FIX', 'failed',
                     '/tmp/staging', '/tmp/active', '2026-01-01T00:00:00')",
            [],
        )
        .unwrap();
    drop(evidence);
    let reported = run();
    let stdout = String::from_utf8_lossy(&reported.stdout);
    let stderr = String::from_utf8_lossy(&reported.stderr);
    assert!(reported.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.contains("evolve auto: failed actions=1 (retry manually: evolve --apply <id>)"),
        "{stdout}"
    );
    std::fs::remove_dir_all(dir).ok();
}
