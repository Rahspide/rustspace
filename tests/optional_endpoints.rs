use rustspace::{
    config::Config,
    index,
    llm::{Chat, HttpChat},
    search,
};
use std::process::Command;

#[test]
fn optional_endpoint_configuration() {
    if let Ok(mode) = std::env::var("RUSTSPACE_TEST_MODE") {
        let mut cfg = Config::from_env();
        if mode == "overrides" {
            assert_eq!(cfg.llm_url, "http://example.test/v1");
            assert_eq!(cfg.llm_model, "chat-model");
            assert_eq!(cfg.embed_url, "http://embedding.test/v1");
            assert_eq!(cfg.embed_model, "embedding-model");
            return;
        }
        assert_eq!(cfg.llm_url, "");
        assert_eq!(cfg.llm_model, "");
        assert_eq!(cfg.embed_url, "");
        assert_eq!(cfg.embed_model, "");
        cfg.skill_dirs = vec![concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/demo-skills").into()];
        cfg.legacy_store = None;
        let mut conn = index::open(std::path::Path::new(":memory:")).unwrap();
        let stats = index::rebuild(&cfg, &mut conn).unwrap();
        // Counted, not hard-coded: the demo corpus grows independently.
        let skills =
            std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/demo-skills"))
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.path().join("SKILL.md").is_file())
                .count();
        assert!(skills > 0, "no demo skills");
        assert_eq!(stats.added, skills);
        assert_eq!(stats.embedded, 0);
        let hits = search::search(&cfg, &conn, "python test", 10).unwrap();
        assert!(hits.iter().any(|hit| hit.name == "python-test-design"));
        assert!(
            HttpChat::new(&cfg)
                .complete("system", "user")
                .unwrap_err()
                .to_string()
                .contains("RUSTSPACE_LLM_URL is not set")
        );
        let args = serde_json::json!({"direction":"test", "skill_name":"python-test-design"});
        let result =
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(rustspace::skills::fix_skill(
                    &cfg,
                    std::path::Path::new(":memory:"),
                    args.as_object().unwrap(),
                ));
        assert!(result.contains("RUSTSPACE_LLM_URL is not set"));
        return;
    }
    let keys = [
        "RUSTSPACE_LLM_URL",
        "RUSTSPACE_LLM_MODEL",
        "EMBEDDING_BASE_URL",
        "EMBEDDING_MODEL",
    ];
    for mode in ["defaults", "overrides"] {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "optional_endpoint_configuration"])
            .env("RUSTSPACE_TEST_MODE", mode);
        for key in keys {
            child.env_remove(key);
        }
        // The pre-rename names still read as fallbacks; a stray one in the
        // ambient environment would leak into the "defaults" run.
        for old in [
            "SKILLROUTER_LLM_URL",
            "SKILLROUTER_LLM_MODEL",
            "SKILLROUTER_TEST_MODE",
        ] {
            child.env_remove(old);
        }
        if mode == "overrides" {
            child
                .env("RUSTSPACE_LLM_URL", "http://example.test/v1")
                .env("RUSTSPACE_LLM_MODEL", "chat-model")
                .env("EMBEDDING_BASE_URL", "http://embedding.test/v1")
                .env("EMBEDDING_MODEL", "embedding-model");
        }
        assert!(child.status().unwrap().success(), "{mode}");
    }
}
