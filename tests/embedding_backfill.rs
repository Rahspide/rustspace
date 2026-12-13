use rustspace::{config::Config, index};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;

/// How many skills the demo corpus holds. Counted, not hard-coded: the fixture
/// set grows independently of this test.
fn demo_skills() -> usize {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/demo-skills");
    let count = std::fs::read_dir(root)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("SKILL.md").is_file())
        .count();
    assert!(count > 0, "no demo skills under {root}");
    count
}

#[test]
fn unchanged_skills_are_embedded_when_endpoint_becomes_available() {
    let mut cfg = Config::from_env();
    cfg.skill_dirs = vec![concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/demo-skills").into()];
    cfg.legacy_store = None;
    cfg.embed_url.clear();
    // SQLite's empty filename creates a private temporary database.
    let mut conn = index::open(Path::new("")).unwrap();
    let skills = demo_skills();
    let first = index::rebuild(&cfg, &mut conn).unwrap();
    assert_eq!((first.added, first.embedded), (skills, 0));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    cfg.embed_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for stream in listener.incoming().take(skills) {
            let mut stream = stream.unwrap();
            let mut request = [0; 8192];
            let n = stream.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..n]).starts_with("POST /v1/embeddings "));
            let body = r#"{"data":[{"embedding":[0.1,0.2]}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    let second = index::rebuild(&cfg, &mut conn).unwrap();
    assert_eq!((second.added, second.embedded), (0, skills));
    server.join().unwrap();
    let count: i64 = conn
        .query_row("SELECT count(*) FROM embeddings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        (second.added, second.embedded, count),
        (0, skills, skills as i64)
    );
    println!(
        "backfill: scanned={} added={} embedded={} count={count}",
        second.scanned, second.added, second.embedded
    );
    // The listener has stopped: a third rebuild must use the existing vectors.
    let third = index::rebuild(&cfg, &mut conn).unwrap();
    assert_eq!((third.embedded, third.embedded_cached), (0, skills));
}
