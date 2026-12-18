use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::routing::post;
use axum::{Json, Router};
use chrono::{DateTime, Local, TimeZone, Utc};
use http_body_util::BodyExt;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::build_app_with_clock;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tower::ServiceExt;
use uuid::Uuid;

async fn spawn_mock_server(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{addr}"), handle)
}

fn unreachable_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn json_request(method: Method, uri: &str, payload: &Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap()
}

fn local_utc(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Local
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .unwrap()
        .with_timezone(&Utc)
}

fn write_entry_fixture(
    dir: &Path,
    created_at: DateTime<Utc>,
    title: &str,
    summary: &str,
    mood: &str,
    tags: &[&str],
) -> Uuid {
    fs::create_dir_all(dir).unwrap();
    let id = Uuid::new_v4();
    let short_id = &id.to_string()[..8];
    let filename = format!("{}_entry_{short_id}.json", created_at.format("%Y-%m-%d"));
    let payload = json!({
        "id": id.to_string(),
        "created_at": created_at.to_rfc3339(),
        "edited_at": null,
        "title": title,
        "summary": summary,
        "mood": mood,
        "tags": tags,
        "action_items": ["Follow up next week"],
        "raw_transcript": format!("Verbatim transcript for {title}."),
        "audio_duration_seconds": 35.0
    });
    fs::write(
        dir.join(filename),
        serde_json::to_string_pretty(&payload).unwrap(),
    )
    .unwrap();
    id
}

fn test_settings(dir: &TempDir, llama_url: String) -> Settings {
    Settings {
        journals_dir: dir.path().to_path_buf(),
        day_boundary_hour: 4,
        llama_server_url: llama_url,
        ..Settings::default()
    }
}

fn mock_llama_completion(draft: Value) -> Value {
    json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": draft.to_string()
            },
            "finish_reason": "stop"
        }]
    })
}

#[tokio::test]
async fn settings_persist_and_disabled_sync_never_calls_llama() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = Arc::clone(&calls);
    let llama_router = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let calls_clone = Arc::clone(&calls_clone);
            async move {
                calls_clone.fetch_add(1, Ordering::SeqCst);
                Json(mock_llama_completion(json!({
                    "title": "Should not run",
                    "overview": "Disabled",
                    "themes": ["none"],
                    "highlights": [],
                    "open_threads": []
                })))
            }
        }),
    );
    let (llama_url, llama_handle) = spawn_mock_server(llama_router).await;

    let tmp = TempDir::new().unwrap();
    // 2026-06-08 (Mon) to 2026-06-14 (Sun) is completed by 2026-06-15 10:00.
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 10, 21, 0),
        "Midweek Focus",
        "Steady progress on the project.",
        "hopeful",
        &["work", "focus", "planning"],
    );

    let now = local_utc(2026, 6, 15, 10, 0);
    let app = build_app_with_clock(
        test_settings(&tmp, llama_url.clone()),
        Arc::new(move || now),
    )
    .unwrap();

    // Default is disabled
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/weekly-reviews/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(response_json(resp).await, json!({ "enabled": false }));

    // Disabled GET /weekly-reviews returns enabled: false, empty list
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/weekly-reviews")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_resp.status(), StatusCode::OK);
    assert_eq!(
        response_json(list_resp).await,
        json!({ "enabled": false, "reviews": [] })
    );

    // Disabled POST /weekly-reviews/sync is a no-op and never calls llama-server
    let sync_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/weekly-reviews/sync")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_resp.status(), StatusCode::OK);
    assert_eq!(
        response_json(sync_resp).await,
        json!({
            "enabled": false,
            "generated_weeks": [],
            "reviews": [],
            "error": null
        })
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Enable via PUT /weekly-reviews/settings and verify persistence across restart
    let put_resp = app
        .clone()
        .oneshot(json_request(
            Method::PUT,
            "/weekly-reviews/settings",
            &json!({ "enabled": true }),
        ))
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::OK);
    assert_eq!(response_json(put_resp).await, json!({ "enabled": true }));

    // Rebuild app to verify persisted state survives restart
    let app_restarted =
        build_app_with_clock(test_settings(&tmp, llama_url), Arc::new(move || now)).unwrap();
    let get_after_restart = app_restarted
        .oneshot(
            Request::builder()
                .uri("/weekly-reviews/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_after_restart.status(), StatusCode::OK);
    assert_eq!(
        response_json(get_after_restart).await,
        json!({ "enabled": true })
    );

    llama_handle.abort();
}

#[tokio::test]
async fn sync_generates_completed_weeks_respecting_day_boundary_and_never_affects_entries_or_streaks()
 {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = Arc::clone(&calls);
    let llama_router = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let calls_clone = Arc::clone(&calls_clone);
            async move {
                let n = calls_clone.fetch_add(1, Ordering::SeqCst) + 1;
                Json(mock_llama_completion(json!({
                    "title": format!("Grounded Week #{n}"),
                    "overview": "A steady week balancing deep work and late-night reflection.",
                    "themes": ["deep work", "rest"],
                    "highlights": ["Wrapped up the core milestone"],
                    "open_threads": ["Plan next sprint"]
                })))
            }
        }),
    );
    let (llama_url, llama_handle) = spawn_mock_server(llama_router).await;

    let tmp = TempDir::new().unwrap();
    // Week 2026-06-08 (Mon) .. 2026-06-14 (Sun):
    // Entry 1: Wed 2026-06-10 21:00 -> Journal Day 2026-06-10
    let entry_wed = write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 10, 21, 0),
        "Midweek Momentum",
        "Good momentum on core tasks.",
        "hopeful",
        &["work", "momentum", "focus"],
    );
    // Entry 2: Mon 2026-06-15 02:30 -> Journal Day 2026-06-14 (Sunday!) under DAY_BOUNDARY_HOUR=4
    let entry_sun_late = write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 15, 2, 30),
        "Late Sunday Reflection",
        "Winding down after midnight.",
        "reflective",
        &["rest", "night", "planning"],
    );
    // Entry 3: Mon 2026-06-15 20:00 -> Journal Day 2026-06-15 (in-progress week 2026-06-15..2026-06-21)
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 15, 20, 0),
        "Monday Kickoff",
        "Started the new week fresh.",
        "grateful",
        &["work", "fresh", "planning"],
    );

    // Current time: Mon 2026-06-15 21:00 -> 2026-06-08..2026-06-14 is completed; 2026-06-15..2026-06-21 is NOT.
    let now = local_utc(2026, 6, 15, 21, 0);
    let app = build_app_with_clock(test_settings(&tmp, llama_url), Arc::new(move || now)).unwrap();

    // Enable Weekly Reviews
    let _ = app
        .clone()
        .oneshot(json_request(
            Method::PUT,
            "/weekly-reviews/settings",
            &json!({ "enabled": true }),
        ))
        .await
        .unwrap();

    // Sync completed weeks
    let sync_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/weekly-reviews/sync")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_resp.status(), StatusCode::OK);
    let sync_body = response_json(sync_resp).await;
    assert_eq!(sync_body["enabled"], true);
    assert_eq!(sync_body["error"], Value::Null);
    assert_eq!(sync_body["generated_weeks"], json!(["2026-06-08"]));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let reviews = sync_body["reviews"].as_array().unwrap();
    assert_eq!(reviews.len(), 1);
    let review = &reviews[0];
    assert_eq!(review["week_start"], "2026-06-08");
    assert_eq!(review["week_end"], "2026-06-14");
    assert_eq!(review["is_model_interpretation"], true);
    assert_eq!(review["interpretation_label"], "Model interpretation");
    assert_eq!(review["title"], "Grounded Week #1");
    assert_eq!(review["source_entry_count"], 2);
    assert_eq!(
        review["source_entry_ids"],
        json!([entry_wed.to_string(), entry_sun_late.to_string()])
    );
    assert_eq!(review["outdated"], false);

    // Second sync is idempotent (no additional LLM call)
    let sync_again = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/weekly-reviews/sync")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let sync_again_body = response_json(sync_again).await;
    assert_eq!(sync_again_body["generated_weeks"], json!([]));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Weekly Reviews NEVER appear as Entries and NEVER affect Streaks
    let entries_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/entries")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let entries = response_json(entries_resp).await;
    assert_eq!(entries.as_array().unwrap().len(), 3);

    let insights_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/insights")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let insights = response_json(insights_resp).await;
    assert_eq!(insights["total_entries"], 3);
    // Streak: 2026-06-15 and 2026-06-14 (2 consecutive days; 2026-06-10 is disconnected)
    assert_eq!(insights["current_streak"], 2);

    llama_handle.abort();
}

#[tokio::test]
async fn editing_entry_marks_review_outdated_and_regenerate_refreshes_or_reports_errors() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = Arc::clone(&calls);
    let llama_router = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let calls_clone = Arc::clone(&calls_clone);
            async move {
                let n = calls_clone.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 2 {
                    // Simulate malformed output on first regeneration attempt to test repair retry
                    return Json(json!({
                        "choices": [{
                            "index": 0,
                            "message": { "role": "assistant", "content": "{\"title\": \"\"}" }
                        }]
                    }));
                }
                Json(mock_llama_completion(json!({
                    "title": format!("Synthesis Version {n}"),
                    "overview": format!("Overview pass {n}."),
                    "themes": ["clarity", "balance"],
                    "highlights": ["Refined notes"],
                    "open_threads": []
                })))
            }
        }),
    );
    let (llama_url, llama_handle) = spawn_mock_server(llama_router).await;

    let tmp = TempDir::new().unwrap();
    let entry_id = write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 10, 21, 0),
        "Original Title",
        "Original summary text.",
        "neutral",
        &["work", "notes", "week"],
    );

    let clock = Arc::new(RwLock::new(local_utc(2026, 6, 16, 10, 0)));
    let clock_reader = Arc::clone(&clock);
    let app = build_app_with_clock(
        test_settings(&tmp, llama_url),
        Arc::new(move || *clock_reader.read().unwrap()),
    )
    .unwrap();

    // Enable and sync
    let _ = app
        .clone()
        .oneshot(json_request(
            Method::PUT,
            "/weekly-reviews/settings",
            &json!({ "enabled": true }),
        ))
        .await
        .unwrap();
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/weekly-reviews/sync")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    // Edit the Entry -> marks 2026-06-08 Weekly Review outdated
    let edit_resp = app
        .clone()
        .oneshot(json_request(
            Method::PATCH,
            &format!("/entries/{entry_id}"),
            &json!({ "summary": "Updated summary after reflection." }),
        ))
        .await
        .unwrap();
    assert_eq!(edit_resp.status(), StatusCode::OK);

    let list_after_edit = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/weekly-reviews")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(list_after_edit["reviews"][0]["outdated"], true);
    assert!(list_after_edit["reviews"][0]["outdated_at"].is_string());

    // Regenerate without confirmation -> 409 CONFIRMATION_REQUIRED
    let unconfirmed = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/weekly-reviews/2026-06-08/regenerate",
            &json!({ "confirmed": false }),
        ))
        .await
        .unwrap();
    assert_eq!(unconfirmed.status(), StatusCode::CONFLICT);
    assert_eq!(
        response_json(unconfirmed).await["error"]["code"],
        "CONFIRMATION_REQUIRED"
    );

    // Non-Monday week_start -> 422 VALIDATION_ERROR
    let non_monday = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/weekly-reviews/2026-06-09/regenerate",
            &json!({ "confirmed": true }),
        ))
        .await
        .unwrap();
    assert_eq!(non_monday.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Regenerate with confirmation -> triggers repair retry (calls 2 & 3) and clears outdated
    let regen_resp = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/weekly-reviews/2026-06-08/regenerate",
            &json!({ "confirmed": true }),
        ))
        .await
        .unwrap();
    assert_eq!(regen_resp.status(), StatusCode::OK);
    let regen_body = response_json(regen_resp).await;
    assert_eq!(regen_body["title"], "Synthesis Version 3");
    assert_eq!(regen_body["outdated"], false);
    assert_eq!(regen_body["outdated_at"], Value::Null);

    // Delete the only source Entry -> review becomes outdated, regenerate returns 409 NO_SOURCE_ENTRIES
    let del_entry = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/entries/{entry_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_entry.status(), StatusCode::OK);

    let regen_empty = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/weekly-reviews/2026-06-08/regenerate",
            &json!({ "confirmed": true }),
        ))
        .await
        .unwrap();
    assert_eq!(regen_empty.status(), StatusCode::CONFLICT);
    assert_eq!(
        response_json(regen_empty).await["error"]["code"],
        "NO_SOURCE_ENTRIES"
    );

    llama_handle.abort();
}

#[tokio::test]
async fn delete_review_trashes_file_and_prevents_auto_regeneration_and_unavailable_llama_is_handled()
 {
    let llama_router = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            Json(mock_llama_completion(json!({
                "title": "Week to Delete",
                "overview": "A brief week overview.",
                "themes": ["quiet"],
                "highlights": [],
                "open_threads": []
            })))
        }),
    );
    let (llama_url, llama_handle) = spawn_mock_server(llama_router).await;

    let tmp = TempDir::new().unwrap();
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 10, 21, 0),
        "Quiet Wednesday",
        "A quiet evening.",
        "neutral",
        &["quiet", "evening", "rest"],
    );

    let now = local_utc(2026, 6, 16, 10, 0);
    let app = build_app_with_clock(test_settings(&tmp, llama_url), Arc::new(move || now)).unwrap();

    // Enable and sync
    let _ = app
        .clone()
        .oneshot(json_request(
            Method::PUT,
            "/weekly-reviews/settings",
            &json!({ "enabled": true }),
        ))
        .await
        .unwrap();
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/weekly-reviews/sync")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    // Delete the review
    let del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/weekly-reviews/2026-06-08")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);
    assert_eq!(
        response_json(del_resp).await,
        json!({ "week_start": "2026-06-08", "status": "deleted" })
    );
    assert!(
        tmp.path()
            .join(".weekly-reviews")
            .join(".trash")
            .join("2026-06-08.json")
            .is_file()
    );

    // Deleting again returns 404
    let del_again = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/weekly-reviews/2026-06-08")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_again.status(), StatusCode::NOT_FOUND);

    // Sync does NOT auto-regenerate an explicitly deleted week
    let sync_after_delete = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/weekly-reviews/sync")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(sync_after_delete["generated_weeks"], json!([]));
    assert_eq!(sync_after_delete["reviews"], json!([]));

    llama_handle.abort();

    // Now test llama-server unavailable on a fresh temp dir
    let tmp_down = TempDir::new().unwrap();
    write_entry_fixture(
        tmp_down.path(),
        local_utc(2026, 6, 10, 21, 0),
        "Entry With Down LLM",
        "Waiting for llama-server.",
        "hopeful",
        &["work", "test", "week"],
    );
    let app_down = build_app_with_clock(
        test_settings(&tmp_down, unreachable_url()),
        Arc::new(move || now),
    )
    .unwrap();
    let _ = app_down
        .clone()
        .oneshot(json_request(
            Method::PUT,
            "/weekly-reviews/settings",
            &json!({ "enabled": true }),
        ))
        .await
        .unwrap();

    let sync_down = app_down
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/weekly-reviews/sync")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_down.status(), StatusCode::OK);
    let sync_down_body = response_json(sync_down).await;
    assert_eq!(sync_down_body["generated_weeks"], json!([]));
    assert!(
        sync_down_body["error"]
            .as_str()
            .unwrap_or("")
            .contains("LLM server is unavailable")
    );

    // Regenerate when llama-server is unavailable -> 503 LLM_UNAVAILABLE
    // Seed an existing review first using a reachable server, then test against unreachable URL.
    let tmp_regen_down = TempDir::new().unwrap();
    write_entry_fixture(
        tmp_regen_down.path(),
        local_utc(2026, 6, 10, 21, 0),
        "Seeded Entry",
        "Will regenerate while LLM is down.",
        "neutral",
        &["work", "test", "week"],
    );
    let (seed_llama_url, seed_llama_handle) = spawn_mock_server(Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            Json(mock_llama_completion(json!({
                "title": "Initial Week",
                "overview": "Seeded overview.",
                "themes": ["seed"],
                "highlights": [],
                "open_threads": []
            })))
        }),
    ))
    .await;
    let app_seed = build_app_with_clock(
        test_settings(&tmp_regen_down, seed_llama_url),
        Arc::new(move || now),
    )
    .unwrap();
    let _ = app_seed
        .clone()
        .oneshot(json_request(
            Method::PUT,
            "/weekly-reviews/settings",
            &json!({ "enabled": true }),
        ))
        .await
        .unwrap();
    let _ = app_seed
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/weekly-reviews/sync")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    seed_llama_handle.abort();

    let app_regen_down = build_app_with_clock(
        test_settings(&tmp_regen_down, unreachable_url()),
        Arc::new(move || now),
    )
    .unwrap();
    let regen_down_resp = app_regen_down
        .oneshot(json_request(
            Method::POST,
            "/weekly-reviews/2026-06-08/regenerate",
            &json!({ "confirmed": true }),
        ))
        .await
        .unwrap();
    assert_eq!(regen_down_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response_json(regen_down_resp).await["error"]["code"],
        "LLM_UNAVAILABLE"
    );
}
