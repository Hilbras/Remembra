use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use remembera::config::Config;
use remembera::http;
use remembera::service::MemoryService;
use remembera::store::Store;
use tower::ServiceExt;

fn app() -> axum::Router {
    super_app()
}

fn super_app() -> axum::Router {
    let store = Store::open_in_memory(None, 128).expect("store");
    let service = Arc::new(MemoryService::new(store, &Config::default()));
    http::router(service, &Config::default())
}

async fn body_json(response: axum::response::Response) -> serde_json::Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn health_is_open() {
    let response = app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["status"], "ok");
}

#[tokio::test]
async fn store_and_search_over_http() {
    let app = app();
    let store_body = serde_json::json!({
        "type": "fact",
        "content": "The user prefers dark mode",
        "tags": ["ui"]
    });
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/memories")
                .header("content-type", "application/json")
                .body(Body::from(store_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let id = json["memory"]["id"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/memories/search?q=dark+mode")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["count"], 1);
    assert_eq!(json["hits"][0]["memory"]["id"], id);

    let response = app
        .oneshot(
            Request::get("/api/v1/memories")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["memories"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn api_key_is_enforced_when_configured() {
    let store = Store::open_in_memory(None, 128).expect("store");
    let config = Config {
        api_key: Some("secret-key".to_string()),
        ..Config::default()
    };
    let service = Arc::new(MemoryService::new(store, &config));
    let app = http::router(service, &config);

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/memories")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .oneshot(
            Request::get("/api/v1/memories")
                .header("authorization", "Bearer secret-key")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn lessons_patterns_feedback_insights_routes() {
    let app = app();

    // Store a memory via HTTP and then capture a lesson causally linked to it.
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/memories")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({"type":"event","content":"deploy failed"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let failed_id = body_json(response).await["memory"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/lessons")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": "never deploy on friday",
                        "lesson_source": "agent_failure",
                        "related": [failed_id]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["memory"]["type"], "lesson");

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/feedback")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({"memory_id": failed_id, "signal": "useful"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/patterns")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/insights")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({"claim": "fridays are risky", "sources": ["t1", "t2"]})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["insight"]["source_count"], 2);

    let response = app
        .oneshot(
            Request::post("/api/v1/maintain")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn unknown_memory_returns_404() {
    let response = app()
        .oneshot(
            Request::get("/api/v1/memories/mem_missing")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn context_and_history_routes() {
    let app = app();
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/memories")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({"type":"fact","content":"context route fact"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let id = body_json(response).await["memory"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/context")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({"query":"context route","maxTokens":200}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["tokenCount"].as_u64().unwrap() <= 200);

    let response = app
        .clone()
        .oneshot(
            Request::patch(format!("/api/v1/memories/{id}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({"content":"updated context route fact"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/memories/{id}/history"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["versions"].as_array().unwrap().len(), 2);

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/audit?limit=10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(!json["events"].as_array().unwrap().is_empty());

    let response = app
        .clone()
        .oneshot(Request::get("/api/v1/quality").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/snapshot")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let snapshot = body_json(response).await;
    assert_eq!(snapshot["format"], "remembera-export");

    // Import the snapshot into a fresh app: one imported, zero skipped.
    let fresh = super_app();
    let response = fresh
        .oneshot(
            Request::post("/api/v1/import")
                .header("content-type", "application/json")
                .body(Body::from(snapshot.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["imported"], 1);
}

#[tokio::test]
async fn batch_and_health_routes() {
    let app = app();
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/memories/batch")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "operation": "store",
                        "items": [{"content": "batch route fact"}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["summary"]["succeeded"], 1);

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/health/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .oneshot(
            Request::get("/api/v1/health/live")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn security_headers_and_cors_are_applied() {
    let store = Store::open_in_memory(None, 128).expect("store");
    let config = Config {
        cors_origin: Some("https://app.example.com".to_string()),
        ..Config::default()
    };
    let service = Arc::new(MemoryService::new(store, &config));
    let app = http::router(service, &config);
    let response = app
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers();
    assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(headers.get("x-frame-options").unwrap(), "DENY");
    assert_eq!(
        headers.get("access-control-allow-origin").unwrap(),
        "https://app.example.com"
    );
}

#[tokio::test]
async fn cors_preflight_returns_204() {
    let app = app();
    let response = app
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/api/v1/memories")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn ui_and_job_routes() {
    let app = app();
    let response = app
        .clone()
        .oneshot(Request::get("/ui").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8_lossy(&bytes);
    assert!(html.contains("Remembera"));

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/jobs/stats")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["stats"].is_object());

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/jobs/maintenance")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["job_id"].as_str().unwrap().starts_with("job_"));

    let response = app
        .oneshot(
            Request::get("/api/v1/webhooks/deliveries")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}
