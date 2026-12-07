use skillrouter::{
    config::Config,
    index,
    llm::{Chat, HttpChat},
    search,
};
use std::process::Command;

#[test]
fn optional_endpoint_configuration() {
    if let Ok(mode) = std::env::var("SKILLROUTER_TEST_MODE") {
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
        assert_eq!(stats.added, 5);
        assert_eq!(stats.embedded, 0);
        let hits = search::search(&cfg, &conn, "python test", 10).unwrap();
        assert!(hits.iter().any(|hit| hit.name == "python-test-design"));
        assert!(
            HttpChat::new(&cfg)
                .complete("system", "user")
                .unwrap_err()
                .to_string()
                .contains("SKILLROUTER_LLM_URL is not set")
        );
        let args = serde_json::json!({"direction":"test", "skill_name":"python-test-design"});
        let result =
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(skillrouter::skills::fix_skill(
                    &cfg,
                    std::path::Path::new(":memory:"),
                    args.as_object().unwrap(),
                ));
        assert!(result.contains("SKILLROUTER_LLM_URL is not set"));
        return;
    }
    let keys = [
        "SKILLROUTER_LLM_URL",
        "SKILLROUTER_LLM_MODEL",
        "EMBEDDING_BASE_URL",
        "EMBEDDING_MODEL",
    ];
    for mode in ["defaults", "overrides"] {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "optional_endpoint_configuration"])
            .env("SKILLROUTER_TEST_MODE", mode);
        for key in keys {
            child.env_remove(key);
        }
        if mode == "overrides" {
            child
                .env("SKILLROUTER_LLM_URL", "http://example.test/v1")
                .env("SKILLROUTER_LLM_MODEL", "chat-model")
                .env("EMBEDDING_BASE_URL", "http://embedding.test/v1")
                .env("EMBEDDING_MODEL", "embedding-model");
        }
        assert!(child.status().unwrap().success(), "{mode}");
    }
}
