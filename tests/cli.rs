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
        "evolve trust: checked=0 promoted=0 rejected=0 skipped=0 deferred=0 failed=0",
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

#[test]
fn evolve_trust_runs_alone_and_rejects_mixing() {
    let dir = scratch("trust-flags");
    let out = Command::new(binary())
        .args(["evolve", "--trust"])
        .env("HOME", &dir)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("RUSTSPACE_LEGACY_STORE", dir.join("skillrouter.db"))
        .env("RUSTSPACE_LLM_URL", "")
        .output()
        .expect("spawn rustspace");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.contains(
            "evolve trust: checked=0 promoted=0 rejected=0 skipped=0 deferred=0 failed=0"
        ),
        "{stdout}"
    );
    for args in [
        &["evolve", "--trust", "--auto"][..],
        &["evolve", "--trust", "--drain"][..],
        &["evolve", "--trust", "--apply", "all"][..],
        &["evolve", "--trust", "--admit", "all"][..],
    ] {
        let out = Command::new(binary()).args(args).output().expect("spawn");
        assert!(!out.status.success(), "{args:?} must fail");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("cannot be combined"), "{args:?}: {stderr}");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn evolve_trust_exits_nonzero_when_the_pass_fails() {
    let dir = scratch("trust-error");
    let run = || {
        Command::new(binary())
            .args(["evolve", "--trust"])
            .env("HOME", &dir)
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("RUSTSPACE_LEGACY_STORE", dir.join("skillrouter.db"))
            .env("RUSTSPACE_LLM_URL", "")
            .output()
            .expect("spawn rustspace")
    };
    assert!(run().status.success(), "first run initializes the stores");

    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    store
        .execute_batch(
            "DROP TABLE skill_events;
             CREATE TABLE skill_events (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 skill_id TEXT NOT NULL, skill_name TEXT NOT NULL DEFAULT '',
                 event_type TEXT NOT NULL, source TEXT NOT NULL DEFAULT '',
                 task_id TEXT NOT NULL DEFAULT '', turn_id TEXT NOT NULL DEFAULT '',
                 agent_id TEXT NOT NULL DEFAULT '', query TEXT NOT NULL DEFAULT '',
                 created_at TEXT NOT NULL
             );",
        )
        .unwrap();
    let skill = dir.join("skills/alpha/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(
        &skill,
        "---\nname: alpha\ndescription: alpha skill\n---\n\n# alpha\n\n1. Run it.\n",
    )
    .unwrap();
    store
        .execute(
            "INSERT INTO skill_records
                 (skill_id, name, path, trust_state, lineage_origin,
                  lineage_created_at, first_seen, last_updated)
             VALUES ('alpha__imp_1', 'alpha', ?1, 'provisional', 'FIXED',
                     '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
            [skill.display().to_string()],
        )
        .unwrap();
    for task in ["task_a", "task_b"] {
        store
            .execute(
                "INSERT INTO skill_trust_observations
                     (skill_id, observation_id, task_id, outcome, source, created_at)
                 VALUES ('alpha__imp_1', ?1, ?2, 'success', 'task_result',
                         '2026-12-06T00:00:00')",
                [format!("task:{task}"), task.to_string()],
            )
            .unwrap();
    }
    drop(store);
    let failed = run();
    let stdout = String::from_utf8_lossy(&failed.stdout);
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "{stdout}");
    assert!(stdout.contains("failed=1"), "{stdout}");
    assert!(
        stderr.contains("evolve --trust: 1 step(s) failed"),
        "{stderr}"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn evolve_trust_honors_limit() {
    let dir = scratch("trust-limit");
    let run = |args: &[&str]| {
        Command::new(binary())
            .args(args)
            .env("HOME", &dir)
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("RUSTSPACE_LEGACY_STORE", dir.join("skillrouter.db"))
            .env("RUSTSPACE_LLM_URL", "")
            .env("RUSTSPACE_TRUST_SEMANTIC", "0")
            .output()
            .expect("spawn rustspace")
    };
    assert!(run(&["evolve", "--trust"]).status.success());
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    for skill_id in ["alpha", "beta"] {
        let path = dir.join(format!("skills/{skill_id}/SKILL.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!("---\nname: {skill_id}\ndescription: {skill_id} skill\n---\n\n# {skill_id}\n\n1. Run it.\n"),
        )
        .unwrap();
        store
            .execute(
                "INSERT INTO skill_records
                     (skill_id, name, path, trust_state, lineage_origin,
                      lineage_created_at, first_seen, last_updated)
                 VALUES (?1, ?1, ?2, 'provisional', 'FIXED',
                         '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
                rusqlite::params![skill_id, path.display().to_string()],
            )
            .unwrap();
        for task in ["task_a", "task_b"] {
            store
                .execute(
                    "INSERT INTO skill_trust_observations
                         (skill_id, observation_id, task_id, outcome, source, created_at)
                     VALUES (?1, ?2, ?3, 'success', 'task_result', '2026-12-06T00:00:00')",
                    rusqlite::params![skill_id, format!("task:{task}"), task],
                )
                .unwrap();
        }
    }
    drop(store);
    for _ in 0..2 {
        let out = run(&["evolve", "--trust", "--limit", "1"]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stdout}");
        assert!(stdout.contains("checked=1 promoted=1"), "{stdout}");
    }
    let out = run(&["evolve", "--trust", "--limit", "0"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--limit must be greater than 0"),
        "{stderr}"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn evolve_simulate_requires_trust_and_reports_deferred() {
    let (ok, help) = stdout(&["evolve", "--help"]);
    assert!(ok && help.contains("--simulate"), "{help}");
    let out = Command::new(binary())
        .args(["evolve", "--simulate"])
        .output()
        .expect("spawn rustspace");
    assert!(
        !out.status.success(),
        "--simulate without --trust must fail"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--simulate requires --trust"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let dir = scratch("trust-deferred");
    let run = |args: &[&str], semantic: &str| {
        Command::new(binary())
            .args(args)
            .env("HOME", &dir)
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("RUSTSPACE_LEGACY_STORE", dir.join("skillrouter.db"))
            .env("RUSTSPACE_LLM_URL", "")
            .env("RUSTSPACE_TRUST_SEMANTIC", semantic)
            .output()
            .expect("spawn rustspace")
    };
    assert!(run(&["evolve", "--trust"], "1").status.success());
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    let path = dir.join("skills/alpha/SKILL.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "---\nname: alpha\ndescription: Use when running the alpha demo skill.\n---\n\n# alpha\n\n1. Run it.\n\n```bash\necho ok\n```\n",
    )
    .unwrap();
    store
        .execute(
            "INSERT INTO skill_records
                 (skill_id, name, path, trust_state, lineage_origin,
                  lineage_created_at, first_seen, last_updated)
             VALUES ('alpha__imp_1', 'alpha', ?1, 'provisional', 'FIXED',
                     '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
            [path.display().to_string()],
        )
        .unwrap();
    for task in ["task_a", "task_b"] {
        store
            .execute(
                "INSERT INTO skill_trust_observations
                     (skill_id, observation_id, task_id, outcome, source, created_at)
                 VALUES ('alpha__imp_1', ?1, ?2, 'success', 'task_result',
                         '2026-12-06T00:00:00')",
                [format!("task:{task}"), task.to_string()],
            )
            .unwrap();
    }
    drop(store);

    // Semantic gate on by default, no LLM configured: fail-closed deferred.
    let deferred = run(&["evolve", "--trust"], "1");
    let stdout = String::from_utf8_lossy(&deferred.stdout);
    assert!(deferred.status.success(), "{stdout}");
    assert!(
        stdout.contains("checked=0 promoted=0 rejected=0 skipped=0 deferred=1 failed=0"),
        "{stdout}"
    );
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    let metadata: String = store
        .query_row(
            "SELECT metadata FROM skill_events
              WHERE event_type = 'trust_evaluated' ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
    assert_eq!(metadata["verdict"], "error");
    assert_eq!(
        metadata["reasons"],
        serde_json::json!(["semantic_unavailable:llm_not_configured"])
    );
    drop(store);

    // --simulate with static-only semantics: simulation has no chat -> deferred.
    let simulated = run(&["evolve", "--trust", "--simulate"], "0");
    let stdout = String::from_utf8_lossy(&simulated.stdout);
    assert!(simulated.status.success(), "{stdout}");
    assert!(
        stdout.contains("checked=0 promoted=0 rejected=0 skipped=0 deferred=1 failed=0"),
        "{stdout}"
    );
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    let metadata: String = store
        .query_row(
            "SELECT metadata FROM skill_events
              WHERE event_type = 'trust_evaluated' ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
    assert_eq!(metadata["simulate_requested"], true);
    assert_eq!(metadata["checks"]["simulation"]["verdict"], "error");
    drop(store);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn evolve_simulate_flag_forces_simulation_over_the_settings_file() {
    let dir = scratch("trust-simulate-force");
    let run = |args: &[&str]| {
        Command::new(binary())
            .args(args)
            .env("HOME", &dir)
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("RUSTSPACE_LEGACY_STORE", dir.join("skillrouter.db"))
            .env("RUSTSPACE_LLM_URL", "")
            .env("RUSTSPACE_TRUST_SEMANTIC", "0")
            .output()
            .expect("spawn rustspace")
    };
    assert!(run(&["evolve", "--trust"]).status.success());
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    for skill_id in ["alpha", "beta"] {
        let path = dir.join(format!("skills/{skill_id}/SKILL.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!("---\nname: {skill_id}\ndescription: Use when running the {skill_id} demo skill.\n---\n\n# {skill_id}\n\n1. Run it.\n\n```bash\necho ok\n```\n"),
        )
        .unwrap();
        store
            .execute(
                "INSERT INTO skill_records
                     (skill_id, name, path, trust_state, lineage_origin,
                      lineage_created_at, first_seen, last_updated)
                 VALUES (?1, ?1, ?2, 'provisional', 'FIXED',
                         '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
                rusqlite::params![skill_id, path.display().to_string()],
            )
            .unwrap();
        for task in ["task_a", "task_b"] {
            store
                .execute(
                    "INSERT INTO skill_trust_observations
                         (skill_id, observation_id, task_id, outcome, source, created_at)
                     VALUES (?1, ?2, ?3, 'success', 'task_result', '2026-12-06T00:00:00')",
                    rusqlite::params![skill_id, format!("{skill_id}:task:{task}"), task],
                )
                .unwrap();
        }
    }
    drop(store);
    std::fs::write(
        dir.join("rustspace-settings.json"),
        r#"{"trust_simulate":false}"#,
    )
    .unwrap();

    // File says no simulation: the gate is static-only and promotes.
    let plain = run(&["evolve", "--trust", "--limit", "1"]);
    let stdout = String::from_utf8_lossy(&plain.stdout);
    assert!(plain.status.success(), "{stdout}");
    assert!(stdout.contains("checked=1 promoted=1"), "{stdout}");
    assert!(stdout.contains("deferred=0"), "{stdout}");

    // `--simulate` forces the simulation layer for this run even though the
    // file says off; with no chat it fails closed as deferred.
    let forced = run(&["evolve", "--trust", "--simulate", "--limit", "1"]);
    let stdout = String::from_utf8_lossy(&forced.stdout);
    assert!(forced.status.success(), "{stdout}");
    assert!(stdout.contains("promoted=0"), "{stdout}");
    assert!(stdout.contains("deferred=1"), "{stdout}");
    let store = rusqlite::Connection::open(dir.join("skillrouter.db")).unwrap();
    let metadata: String = store
        .query_row(
            "SELECT metadata FROM skill_events
              WHERE event_type = 'trust_evaluated' ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
    assert_eq!(metadata["simulate_requested"], true);
    assert_eq!(metadata["checks"]["simulation"]["verdict"], "error");
    drop(store);
    std::fs::remove_dir_all(dir).ok();
}
