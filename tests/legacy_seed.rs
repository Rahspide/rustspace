//! The dashboard lists skills from `skill_records`, which only `rebuild` can
//! fill on a fresh install: `load_legacy` opens the store read-only. These
//! tests pin what the seed writes and that it never writes twice.

use rusqlite::Connection;
use rustspace::config::Config;
use rustspace::index;
use rustspace::schema;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

struct Fixture {
    dir: PathBuf,
    skills: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ss-seed-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let skills = dir.join("skills");
        std::fs::create_dir_all(&skills).unwrap();
        Self {
            store: dir.join("legacy/skillrouter.db"),
            skills,
            dir,
        }
    }

    fn config(&self) -> Config {
        let mut cfg = Config::from_env();
        cfg.skill_dirs = vec![self.skills.clone()];
        cfg.index_db = self.dir.join("index.db");
        cfg.legacy_store = Some(self.store.clone());
        cfg.embed_url.clear();
        cfg
    }

    /// A SKILL.md at `relative`, with a fixed mtime when `secs` is given.
    fn skill(&self, relative: &str, name: &str, secs: Option<u64>) -> PathBuf {
        let path = self.skills.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!("---\nname: {name}\ndescription: {name} does a thing\n---\nbody\n"),
        )
        .unwrap();
        if let Some(secs) = secs {
            set_mtime(&path, secs);
        }
        path
    }

    fn rebuild(&self) -> Connection {
        let cfg = self.config();
        let mut index_conn = index::open(&self.dir.join("index.db")).unwrap();
        index::rebuild(&cfg, &mut index_conn).unwrap();
        Connection::open(&self.store).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn set_mtime(path: &Path, secs: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(secs)))
        .unwrap();
}

fn rows(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM skill_records", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn seeds_an_empty_store_from_the_index() {
    let fixture = Fixture::new("empty");
    fixture.skill("alpha/SKILL.md", "alpha-skill", None);
    fixture.skill("cat/beta/SKILL.md", "beta-skill", None);

    let conn = fixture.rebuild();

    assert_eq!(rows(&conn), 2, "one skill_records row per indexed doc");
    let ids: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT skill_id FROM skill_records ORDER BY skill_id")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<rusqlite::Result<Vec<String>>>().unwrap()
    };
    assert_eq!(
        ids,
        vec!["alpha-skill".to_string(), "beta-skill".to_string()]
    );
}

#[test]
fn a_production_store_path_does_not_seed_a_second_row() {
    let fixture = Fixture::new("prod");
    // The store was written inside the container; the host sees the same tree
    // under `~/.agents/skills`. Matching is by the tail below the skills root,
    // whichever of the two roots the path was written with.
    fixture.skill(".agents/skills/cat/x/SKILL.md", "x", None);
    schema::init_store(&fixture.store).unwrap();
    Connection::open(&fixture.store)
        .unwrap()
        .execute(
            "INSERT INTO skill_records
                 (skill_id, name, path, lineage_created_at, first_seen, last_updated)
             VALUES ('x', 'x', '/home/u/agents-skills/cat/x/SKILL.md',
                     '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();

    let conn = fixture.rebuild();

    assert_eq!(
        rows(&conn),
        1,
        "the container path already covers this skill"
    );
}

#[test]
fn a_skill_already_in_the_store_under_another_path_is_not_seeded() {
    let fixture = Fixture::new("name");
    fixture.skill("cat/x/SKILL.md", "x", None);
    schema::init_store(&fixture.store).unwrap();
    Connection::open(&fixture.store)
        .unwrap()
        .execute(
            "INSERT INTO skill_records
                 (skill_id, name, path, lineage_created_at, first_seen, last_updated)
             VALUES ('x', 'x', '/somewhere/else/x/SKILL.md',
                     '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();

    let conn = fixture.rebuild();

    assert_eq!(rows(&conn), 1, "same name, so no second dashboard row");
}

#[test]
fn a_second_rebuild_inserts_nothing() {
    let fixture = Fixture::new("rerun");
    fixture.skill("alpha/SKILL.md", "alpha-skill", None);

    assert_eq!(rows(&fixture.rebuild()), 1);
    let conn = fixture.rebuild();

    assert_eq!(rows(&conn), 1, "the seed is idempotent");
}

#[test]
fn seeded_rows_are_provisional_and_keep_the_file_time() {
    let fixture = Fixture::new("trust");
    // 2020-09-13T12:26:40Z, so a "now" timestamp cannot pass the check.
    fixture.skill("alpha/SKILL.md", "alpha-skill", Some(1_600_000_000));

    let conn = fixture.rebuild();

    let (trust, first_seen, last_updated, hash): (String, String, String, String) = conn
        .query_row(
            "SELECT trust_state, first_seen, last_updated, lineage_content_hash
             FROM skill_records WHERE skill_id = 'alpha-skill'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(trust, "provisional");
    assert_eq!(first_seen, "2020-09-13T12:26:40");
    assert_eq!(last_updated, "2020-09-13T12:26:40");
    assert_eq!(hash.len(), 64, "content hash comes from the docs row");
}
