//! Synthetic fixture search checks, isolated from the user index.

use serde::Deserialize;
use std::process::Command;

#[derive(Deserialize)]
struct Golden {
    queries: Vec<GoldenQuery>,
}

#[derive(Deserialize)]
struct GoldenQuery {
    query: String,
    #[serde(default)]
    results: Vec<(String, f64)>,
}

#[derive(Deserialize)]
struct Response {
    results: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    name: String,
}

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_skillrouter")
}

fn run_search(db: &std::path::Path, query: &str, limit: usize) -> Response {
    let out = Command::new(binary())
        .env("SKILLROUTER_DB", db)
        .env(
            "SKILLROUTER_LEGACY_STORE",
            db.with_file_name("skillrouter.db"),
        )
        .env("EMBEDDING_BASE_URL", "http://127.0.0.1:1/v1")
        .args(["search", query, "--limit", &limit.to_string(), "--json"])
        .output()
        .expect("spawn skillrouter");
    assert!(
        out.status.success(),
        "search failed for {query:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("search --json must return SearchResponse")
}

#[test]
fn golden_set_overlap() {
    let root = std::env::temp_dir().join(format!("skillrouter-parity-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let db = root.join("index.db");
    let status = Command::new(binary())
        .env("SKILLROUTER_DB", &db)
        .env("SKILLROUTER_LEGACY_STORE", root.join("skillrouter.db"))
        .env(
            "SKILLROUTER_DIRS",
            concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/demo-skills"),
        )
        .env("EMBEDDING_BASE_URL", "http://127.0.0.1:1/v1")
        .args(["index", "--quiet"])
        .status()
        .expect("spawn index");
    assert!(status.success());

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/golden-skills.json");
    let golden: Golden =
        serde_json::from_str(&std::fs::read_to_string(path).expect("read golden set"))
            .expect("parse golden set");

    let mut top3_total = 0usize;
    let mut top10_total = 0usize;
    let mut top1_exact = 0usize;
    let mut measured = 0usize;

    for case in golden.queries.iter().filter(|q| !q.results.is_empty()) {
        let got = run_search(&db, &case.query, 10);
        let want: Vec<&str> = case.results.iter().map(|(n, _)| n.as_str()).collect();
        let have: Vec<&str> = got.results.iter().map(|h| h.name.as_str()).collect();

        let t3 = have
            .iter()
            .take(3)
            .filter(|n| want.iter().take(3).any(|w| w == *n))
            .count();
        let t10 = have.iter().filter(|n| want.iter().any(|w| w == *n)).count();
        if have.first() == want.first() {
            top1_exact += 1;
        }
        top3_total += t3;
        top10_total += t10;
        measured += 1;
        println!(
            "{:32} top3={t3}/3 top10={t10}/10  rust1={:?}",
            case.query,
            have.first()
        );
    }

    if measured == 0 {
        eprintln!("skipping parity: golden set has no captured results");
        return;
    }
    let top3_ratio = top3_total as f64 / measured as f64;
    let top10_ratio = top10_total as f64 / measured as f64;
    println!(
        "\nmeasured {measured} queries: top-1 exact {top1_exact}, top-3 {:.0}%, top-10 {:.0}%",
        top3_ratio * 100.0,
        top10_ratio * 100.0
    );

    // Floors are deliberately below 100%: the port is a reimplementation, and
    // the live ranking carries state we do not reproduce bit for bit. These
    // catch real regressions (bad tokenisation, missing rerank) without
    // pretending to be an equality test.
    assert!(top3_ratio >= 0.40, "top-3 overlap {top3_ratio:.2} < 0.40");
    assert!(
        top10_ratio >= 0.40,
        "top-10 overlap {top10_ratio:.2} < 0.40"
    );
}

#[test]
fn empty_query_is_not_a_crash() {
    if !std::path::Path::new("/dev/null").exists() {
        return;
    }
    let out = Command::new(binary())
        .env(
            "SKILLROUTER_DB",
            std::env::temp_dir().join(format!("skillrouter-empty-{}.db", std::process::id())),
        )
        .args(["search", "   ", "--limit", "3", "--json"])
        .output()
        .expect("spawn");
    // Either a clean usage error or an empty result list is fine; a panic is not.
    assert!(
        out.status.success() || String::from_utf8_lossy(&out.stderr).contains("usage"),
        "unexpected failure: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
