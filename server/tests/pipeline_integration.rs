use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Multipart;
use axum::http::{Method, Request, StatusCode, header};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::build_app;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tower::ServiceExt;

async fn spawn_mock_server(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{addr}"), handle)
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn multipart_audio_request(filename: &str, bytes: &[u8]) -> Request<Body> {
    let boundary = "----NightlyTestBoundary7MA4YWxkTrZu0gW";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"{filename}\"\r\nContent-Type: audio/webm\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    Request::builder()
        .method(Method::POST)
        .uri("/transcribe")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap()
}

fn json_request(method: Method, uri: &str, payload: &Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap()
}

fn unreachable_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

#[tokio::test]
async fn health_reports_transcription_and_processing_independently() {
    let whisper_router =
        Router::new().route("/health", get(|| async { Json(json!({"status": "ok"})) }));
    let (whisper_url, whisper_handle) = spawn_mock_server(whisper_router).await;

    let tmp = TempDir::new().unwrap();
    let mut settings = Settings::default();
    settings.journals_dir = tmp.path().to_path_buf();
    settings.whisper_server_url = whisper_url;
    settings.llama_server_url = unreachable_url();
    settings.sidecar_health_timeout_ms = 500;

    let app = build_app(settings).unwrap();

    // Whisper up, llama down -> degraded, transcription ready, processing not ready (ADR-0003)
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = response_json(resp).await;
    assert_eq!(body["status"], "degraded");
    assert_eq!(body["transcription"]["ready"], true);
    assert_eq!(body["processing"]["ready"], false);

    // Now start both whisper and llama mocks -> ready
    let llama_router =
        Router::new().route("/health", get(|| async { Json(json!({"status": "ok"})) }));
    let (llama_url, llama_handle) = spawn_mock_server(llama_router).await;
    let mut both_settings = Settings::default();
    both_settings.journals_dir = tmp.path().to_path_buf();
    both_settings.whisper_server_url = format!(
        "http://{}",
        both_settings
            .whisper_server_url
            .trim_start_matches("http://")
    );
    // Reuse running whisper mock URL via fresh settings
    let (whisper2_url, whisper2_handle) = spawn_mock_server(
        Router::new().route("/health", get(|| async { Json(json!({"status": "ok"})) })),
    )
    .await;
    both_settings.whisper_server_url = whisper2_url;
    both_settings.llama_server_url = llama_url;
    both_settings.sidecar_health_timeout_ms = 500;

    let app2 = build_app(both_settings).unwrap();
    let resp2 = app2
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);
    let body2 = response_json(resp2).await;
    assert_eq!(body2["status"], "ready");
    assert_eq!(body2["transcription"]["ready"], true);
    assert_eq!(body2["processing"]["ready"], true);

    whisper_handle.abort();
    whisper2_handle.abort();
    llama_handle.abort();
}

#[tokio::test]
async fn transcribe_returns_transcript_and_duration_and_persists_no_audio() {
    let whisper_router = Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
        .route(
            "/inference",
            post(|mut multipart: Multipart| async move {
                let mut got_file = false;
                while let Ok(Some(field)) = multipart.next_field().await {
                    if field.name() == Some("file") {
                        let bytes = field.bytes().await.unwrap();
                        got_file = !bytes.is_empty();
                    }
                }
                assert!(got_file, "expected audio file part");
                Json(json!({
                    "text": "  Had a long walk by the river tonight and felt peaceful.  ",
                    "duration": 18.4
                }))
            }),
        );
    let (whisper_url, whisper_handle) = spawn_mock_server(whisper_router).await;

    let tmp = TempDir::new().unwrap();
    let mut settings = Settings::default();
    settings.journals_dir = tmp.path().to_path_buf();
    settings.whisper_server_url = whisper_url;
    settings.llama_server_url = unreachable_url();

    let app = build_app(settings).unwrap();
    let resp = app
        .clone()
        .oneshot(multipart_audio_request(
            "night.webm",
            b"fake-webm-audio-bytes",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = response_json(resp).await;
    assert_eq!(
        body["transcript"],
        "Had a long walk by the river tonight and felt peaceful."
    );
    assert_eq!(body["audio_duration_seconds"], 18.4);

    // No Recording file persisted in journals_dir
    let files: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .collect();
    assert!(
        files.is_empty(),
        "No recording files should be persisted on disk"
    );

    // Empty upload rejected with 422
    let empty_resp = app
        .oneshot(multipart_audio_request("empty.webm", b""))
        .await
        .unwrap();
    assert_eq!(empty_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    whisper_handle.abort();
}

#[tokio::test]
async fn transcribe_enforces_duration_bounds_and_unavailable_envelope() {
    // 1. Audio too short -> 422
    let short_router = Router::new().route(
        "/inference",
        post(|| async { Json(json!({"text": "hi", "duration": 0.8})) }),
    );
    let (short_url, short_handle) = spawn_mock_server(short_router).await;

    let tmp = TempDir::new().unwrap();
    let mut settings = Settings::default();
    settings.journals_dir = tmp.path().to_path_buf();
    settings.whisper_server_url = short_url;
    settings.min_recording_seconds = 2.0;

    let app = build_app(settings).unwrap();
    let resp = app
        .oneshot(multipart_audio_request("short.webm", b"short-audio"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    short_handle.abort();

    // 2. Audio too long (> 600s) -> 413
    let long_router = Router::new().route(
        "/inference",
        post(|| async { Json(json!({"text": "very long", "duration": 612.0})) }),
    );
    let (long_url, long_handle) = spawn_mock_server(long_router).await;
    let mut long_settings = Settings::default();
    long_settings.journals_dir = tmp.path().to_path_buf();
    long_settings.whisper_server_url = long_url;

    let long_app = build_app(long_settings).unwrap();
    let long_resp = long_app
        .oneshot(multipart_audio_request("long.webm", b"long-audio"))
        .await
        .unwrap();
    assert_eq!(long_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    long_handle.abort();

    // 3. Whisper unavailable -> 503 TRANSCRIPTION_UNAVAILABLE
    let mut down_settings = Settings::default();
    down_settings.journals_dir = tmp.path().to_path_buf();
    down_settings.whisper_server_url = unreachable_url();
    let down_app = build_app(down_settings).unwrap();
    let down_resp = down_app
        .oneshot(multipart_audio_request("clip.webm", b"some-audio"))
        .await
        .unwrap();
    assert_eq!(down_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let down_body = response_json(down_resp).await;
    assert_eq!(down_body["error"]["code"], "TRANSCRIPTION_UNAVAILABLE");
    assert_eq!(down_body["error"]["retryable"], true);
}

#[tokio::test]
async fn process_generates_draft_repairs_invalid_output_and_handles_reprocess() {
    let calls = Arc::new(AtomicUsize::new(0));
    let captured_bodies = Arc::new(Mutex::new(Vec::<Value>::new()));

    let llama_router = Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
        .route(
            "/v1/chat/completions",
            post({
                let calls = Arc::clone(&calls);
                let captured_bodies = Arc::clone(&captured_bodies);
                move |Json(req_body): Json<Value>| {
                    let calls = Arc::clone(&calls);
                    let captured_bodies = Arc::clone(&captured_bodies);
                    async move {
                        captured_bodies.lock().await.push(req_body);
                        let n = calls.fetch_add(1, Ordering::SeqCst);
                        // First call returns invalid Draft (only 1 tag) to verify repair retry.
                        if n == 0 {
                            return Json(json!({
                                "choices": [{
                                    "message": {
                                        "content": serde_json::to_string(&json!({
                                            "title": "River Walk",
                                            "summary": "Walked by the river.",
                                            "mood": "reflective",
                                            "tags": ["only-one"],
                                            "action_items": []
                                        })).unwrap()
                                    }
                                }]
                            }));
                        }
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "content": serde_json::to_string(&json!({
                                        "title": "Quiet Walk by the River",
                                        "summary": "I took a slow evening walk by the river and felt grounded.",
                                        "mood": "grateful",
                                        "tags": ["Walk", "River", "Evening"],
                                        "action_items": ["Pack rain jacket for tomorrow"]
                                    })).unwrap()
                                }
                            }]
                        }))
                    }
                }
            }),
        );

    let (llama_url, llama_handle) = spawn_mock_server(llama_router).await;
    let tmp = TempDir::new().unwrap();
    let mut settings = Settings::default();
    settings.journals_dir = tmp.path().to_path_buf();
    settings.llama_server_url = llama_url;

    let app = build_app(settings).unwrap();

    // 1. POST /process succeeds after 1 repair attempt, normalizes tags, writes nothing to disk
    let process_resp = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/process",
            &json!({
                "transcript": "I walked by the river tonight and need to pack my rain jacket.",
                "existing_tags": ["walk", "gratitude"],
                "prompt": "What moment from today is still lingering with you?"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(process_resp.status(), StatusCode::OK);
    let draft = response_json(process_resp).await;
    assert_eq!(draft["title"], "Quiet Walk by the River");
    assert_eq!(draft["mood"], "grateful");
    assert_eq!(draft["tags"], json!(["walk", "river", "evening"]));
    assert_eq!(
        draft["action_items"],
        json!(["Pack rain jacket for tomorrow"])
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "expected 1 initial + 1 repair call"
    );

    // Verify existing_tags and prompt were included in the user prompt
    {
        let bodies = captured_bodies.lock().await;
        let user_msg = bodies[0]["messages"][1]["content"].as_str().unwrap();
        assert!(user_msg.contains("walk, gratitude"));
        assert!(user_msg.contains("What moment from today is still lingering with you?"));
    }

    // Still nothing written to disk by /process
    let files_before_save: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .collect();
    assert!(files_before_save.is_empty());

    // 2. Save Entry, then POST /entries/{id}/reprocess returns a fresh Draft without mutating Entry
    let create_resp = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/entries",
            &json!({
                "title": "Original Title",
                "summary": "Original summary.",
                "mood": "neutral",
                "tags": ["orig", "saved", "entry"],
                "action_items": [],
                "raw_transcript": "Original immutable transcript.",
                "audio_duration_seconds": 12.0,
                "prompt": "What are you grateful for?"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created = response_json(create_resp).await;
    let entry_id = created["id"].as_str().unwrap();

    let reprocess_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/entries/{entry_id}/reprocess"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reprocess_resp.status(), StatusCode::OK);
    let reprocessed = response_json(reprocess_resp).await;
    assert_eq!(reprocessed["title"], "Quiet Walk by the River");

    // Original saved Entry on disk remains untouched
    let get_resp = app
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{entry_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::OK);
    let fetched = response_json(get_resp).await;
    assert_eq!(fetched["title"], "Original Title");
    assert_eq!(fetched["raw_transcript"], "Original immutable transcript.");

    llama_handle.abort();
}

#[tokio::test]
async fn process_returns_stage_specific_error_envelopes_for_unavailable_invalid_and_timeout() {
    let tmp = TempDir::new().unwrap();

    // 1. Unavailable -> 503 LLM_UNAVAILABLE
    let mut down_settings = Settings::default();
    down_settings.journals_dir = tmp.path().to_path_buf();
    down_settings.llama_server_url = unreachable_url();
    let down_app = build_app(down_settings).unwrap();

    let resp = down_app
        .oneshot(json_request(
            Method::POST,
            "/process",
            &json!({ "transcript": "Testing unavailable LLM." }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(resp).await;
    assert_eq!(body["error"]["code"], "LLM_UNAVAILABLE");
    assert_eq!(body["error"]["retryable"], true);

    // 2. Invalid output even after repair -> 502 PROCESSING_FAILED
    let invalid_router = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            Json(json!({
                "choices": [{
                    "message": { "content": "not valid json at all" }
                }]
            }))
        }),
    );
    let (invalid_url, invalid_handle) = spawn_mock_server(invalid_router).await;
    let mut invalid_settings = Settings::default();
    invalid_settings.journals_dir = tmp.path().to_path_buf();
    invalid_settings.llama_server_url = invalid_url;
    let invalid_app = build_app(invalid_settings).unwrap();

    let invalid_resp = invalid_app
        .oneshot(json_request(
            Method::POST,
            "/process",
            &json!({ "transcript": "Testing invalid LLM output." }),
        ))
        .await
        .unwrap();
    assert_eq!(invalid_resp.status(), StatusCode::BAD_GATEWAY);
    let invalid_body = response_json(invalid_resp).await;
    assert_eq!(invalid_body["error"]["code"], "PROCESSING_FAILED");
    assert_eq!(invalid_body["error"]["retryable"], true);
    invalid_handle.abort();

    // 3. Timeout -> 504 PROCESSING_TIMEOUT
    let slow_router = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            Json(json!({ "choices": [] }))
        }),
    );
    let (slow_url, slow_handle) = spawn_mock_server(slow_router).await;
    let mut slow_settings = Settings::default();
    slow_settings.journals_dir = tmp.path().to_path_buf();
    slow_settings.llama_server_url = slow_url;
    slow_settings.process_timeout_ms = 120;
    let slow_app = build_app(slow_settings).unwrap();

    let timeout_resp = slow_app
        .oneshot(json_request(
            Method::POST,
            "/process",
            &json!({ "transcript": "Testing slow LLM timeout." }),
        ))
        .await
        .unwrap();
    assert_eq!(timeout_resp.status(), StatusCode::GATEWAY_TIMEOUT);
    let timeout_body = response_json(timeout_resp).await;
    assert_eq!(timeout_body["error"]["code"], "PROCESSING_TIMEOUT");
    assert_eq!(timeout_body["error"]["retryable"], true);
    slow_handle.abort();
}
