//! Automated parity verification against legacy Python plaintext `journals/` fixtures
//! and REST API contracts (ADR-0001, ADR-0002, ADR-0003, ADR-0007).

use std::fs;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Local, TimeZone, Utc};
use http_body_util::BodyExt;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::{build_app, build_app_with_clock};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

async fn response_bytes(response: axum::response::Response) -> Vec<u8> {
    response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = response_bytes(response).await;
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

fn test_settings(dir: &TempDir) -> Settings {
    Settings {
        journals_dir: dir.path().to_path_buf(),
        day_boundary_hour: 4,
        ..Settings::default()
    }
}

#[tokio::test]
async fn legacy_python_plaintext_fixtures_load_and_preserve_contract() {
    let tmp = TempDir::new().unwrap();
    fs::create_dir_all(tmp.path().join(".trash")).unwrap();

    // 1. Pre-Prompts legacy fixture (no `prompt` field at all, un-normalized tags)
    let id_legacy = Uuid::parse_str("a3f9c2d1-1111-4111-8111-111111111111").unwrap();
    let t_legacy = Utc.with_ymd_and_hms(2025, 11, 4, 19, 32, 0).unwrap();
    let legacy_json = json!({
        "id": id_legacy.to_string(),
        "created_at": "2025-11-04T19:32:00Z",
        "edited_at": null,
        "title": "A Tough Day Redeemed by an Evening Run",
        "summary": "Work felt overwhelming, then an evening run helped reset.",
        "raw_transcript": "Today was really tough at work, but I went for a long run.",
        "mood": "reflective",
        "tags": [" Work ", "MENTAL HEALTH", "Exercise"],
        "action_items": ["Block focus time tomorrow morning"],
        "audio_duration_seconds": 47
    });
    fs::write(
        tmp.path()
            .join("2025-11-04_a-tough-day-redeemed-by-an-evening-run_a3f9c2d1.json"),
        serde_json::to_string_pretty(&legacy_json).unwrap() + "\n",
    )
    .unwrap();

    // 2. Fixture with `prompt`, `edited_at`, and an extra unknown field (Python ConfigDict extra="ignore")
    let id_prompted = Uuid::parse_str("b4e8d3e2-2222-4222-8222-222222222222").unwrap();
    let prompted_json = json!({
        "id": id_prompted.to_string(),
        "created_at": "2025-11-05T20:15:00Z",
        "edited_at": "2025-11-05T20:20:00Z",
        "title": "Grateful With Context",
        "summary": "Reflected on a supportive conversation.",
        "raw_transcript": "Spoke with a friend and felt grateful.",
        "mood": "grateful",
        "tags": ["friends", "gratitude", "evening"],
        "action_items": [],
        "audio_duration_seconds": 21.5,
        "prompt": "What moment from today is still lingering with you?",
        "legacy_extra_field": "must-be-ignored"
    });
    // Intentionally renamed filename to verify fallback UUID scan parity with Python `_locate_entry`
    fs::write(
        tmp.path().join("manually-renamed-entry.json"),
        serde_json::to_string_pretty(&prompted_json).unwrap() + "\n",
    )
    .unwrap();

    // 3. Corrupted JSON file in journals/ must be gracefully skipped
    fs::write(tmp.path().join("2025-11-06_corrupted_deadbeef.json"), "{not-valid-json").unwrap();

    // 4. Entry in .trash/ must be ignored by list, tags, insights, and export
    let id_trashed = Uuid::parse_str("c5f7e4f3-3333-4333-8333-333333333333").unwrap();
    let trashed_json = json!({
        "id": id_trashed.to_string(),
        "created_at": "2025-11-06T21:00:00Z",
        "edited_at": null,
        "title": "Trashed Entry",
        "summary": "Should never appear.",
        "raw_transcript": "Deleted recording transcript.",
        "mood": "sad",
        "tags": ["trash-only", "hidden", "ignored"],
        "action_items": [],
        "audio_duration_seconds": 12.0
    });
    fs::write(
        tmp.path()
            .join(".trash")
            .join("2025-11-06_trashed-note_c5f7e4f3.json"),
        serde_json::to_string_pretty(&trashed_json).unwrap() + "\n",
    )
    .unwrap();

    let app = build_app(test_settings(&tmp)).unwrap();

    // GET /entries returns only the 2 valid non-trashed entries, newest first
    let list_resp = app
        .clone()
        .oneshot(Request::builder().uri("/entries").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list = response_json(list_resp).await;
    let arr = list.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["id"], id_prompted.to_string());
    assert_eq!(arr[0]["valence"], 1);
    assert_eq!(arr[1]["id"], id_legacy.to_string());
    assert_eq!(arr[1]["valence"], 0);
    assert_eq!(arr[1]["tags"], json!(["work", "mental health", "exercise"]));

    // Fallback lookup by ID works for manually renamed file
    let detail_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{id_prompted}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(detail_resp.status(), StatusCode::OK);
    let detail = response_json(detail_resp).await;
    assert_eq!(
        detail["prompt"],
        "What moment from today is still lingering with you?"
    );
    assert_eq!(detail["edited_at"], "2025-11-05T20:20:00Z");

    // Pre-Prompts fixture has `prompt: null` and integer `audio_duration_seconds` deserialized cleanly
    let legacy_detail_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{id_legacy}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(legacy_detail_resp.status(), StatusCode::OK);
    let legacy_detail = response_json(legacy_detail_resp).await;
    assert!(legacy_detail["prompt"].is_null());
    assert_eq!(legacy_detail["audio_duration_seconds"], 47.0);
    assert_eq!(legacy_detail["created_at"], t_legacy.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));

    // Trashed entry is unreachable via GET /entries/{id} and excluded from GET /tags
    let trashed_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{id_trashed}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(trashed_resp.status(), StatusCode::NOT_FOUND);

    let tags = response_json(
        app.oneshot(Request::builder().uri("/tags").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    let tag_values: Vec<&str> = tags
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(!tag_values.contains(&"trash-only"));
    assert!(tag_values.contains(&"mental health"));
}

#[tokio::test]
async fn all_eight_moods_map_to_expected_valences() {
    let tmp = TempDir::new().unwrap();
    let app = build_app(test_settings(&tmp)).unwrap();

    let expected = [
        ("grateful", 1),
        ("excited", 1),
        ("hopeful", 1),
        ("reflective", 0),
        ("neutral", 0),
        ("anxious", -1),
        ("frustrated", -1),
        ("sad", -1),
    ];

    for (mood, valence) in expected {
        let create_resp = app
            .clone()
            .oneshot(json_request(
                Method::POST,
                "/entries",
                &json!({
                    "title": format!("Mood {mood}"),
                    "summary": format!("Testing mood {mood}."),
                    "mood": mood,
                    "tags": ["mood", "parity", mood],
                    "action_items": [],
                    "raw_transcript": format!("Transcript for {mood}."),
                    "audio_duration_seconds": 10.0
                }),
            ))
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created = response_json(create_resp).await;
        let id = created["id"].as_str().unwrap();

        let detail = response_json(
            app.clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/entries/{id}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(detail["mood"], mood);
        assert_eq!(detail["valence"], valence);
    }
}

#[tokio::test]
async fn legacy_python_weekly_review_fixtures_load_and_stay_separate_from_entries() {
    let tmp = TempDir::new().unwrap();
    let weekly_dir = tmp.path().join(".weekly-reviews");
    fs::create_dir_all(&weekly_dir).unwrap();

    let entry_id = Uuid::new_v4();
    let review_id = Uuid::new_v4();
    let entry_created = Local
        .with_ymd_and_hms(2026, 5, 6, 21, 0, 0)
        .single()
        .unwrap()
        .with_timezone(&Utc);

    let entry_json = json!({
        "id": entry_id.to_string(),
        "created_at": entry_created.to_rfc3339(),
        "edited_at": null,
        "title": "Midweek Entry",
        "summary": "Steady work week.",
        "raw_transcript": "Today was steady.",
        "mood": "hopeful",
        "tags": ["work", "steady", "week"],
        "action_items": [],
        "audio_duration_seconds": 14.0
    });
    fs::write(
        tmp.path().join(format!(
            "2026-05-06_midweek-entry_{}.json",
            &entry_id.to_string()[..8]
        )),
        serde_json::to_string_pretty(&entry_json).unwrap() + "\n",
    )
    .unwrap();

    fs::write(
        weekly_dir.join("state.json"),
        serde_json::to_string_pretty(&json!({ "enabled": true, "deleted_weeks": [] })).unwrap()
            + "\n",
    )
    .unwrap();

    let review_json = json!({
        "id": review_id.to_string(),
        "week_start": "2026-05-04",
        "week_end": "2026-05-10",
        "generated_at": "2026-05-11T09:00:00Z",
        "is_model_interpretation": true,
        "interpretation_label": "Model interpretation",
        "title": "Legacy Python Weekly Review",
        "overview": "A calm and steady week.",
        "themes": ["steady pace"],
        "highlights": ["Kept a sustainable rhythm"],
        "open_threads": [],
        "source_entry_ids": [entry_id.to_string()],
        "source_entry_count": 1,
        "source_fingerprint": "legacy-python-sha256",
        "outdated": false,
        "outdated_at": null
    });
    fs::write(
        weekly_dir.join("2026-05-04.json"),
        serde_json::to_string_pretty(&review_json).unwrap() + "\n",
    )
    .unwrap();

    let fixed_now = Local
        .with_ymd_and_hms(2026, 5, 11, 10, 0, 0)
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let app = build_app_with_clock(test_settings(&tmp), Arc::new(move || fixed_now)).unwrap();

    // Settings loaded from Python state.json
    let settings = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/weekly-reviews/settings")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(settings["enabled"], true);

    // Weekly Review loaded from Python JSON fixture
    let reviews_resp = response_json(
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
    assert_eq!(reviews_resp["enabled"], true);
    let reviews = reviews_resp["reviews"].as_array().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0]["id"], review_id.to_string());
    assert_eq!(reviews[0]["title"], "Legacy Python Weekly Review");
    assert_eq!(reviews[0]["interpretation_label"], "Model interpretation");

    // Weekly Reviews never appear in /entries or affect Streak in /insights
    let entries = response_json(
        app.clone()
            .oneshot(Request::builder().uri("/entries").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(entries.as_array().unwrap().len(), 1);

    let insights = response_json(
        app.oneshot(Request::builder().uri("/insights").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(insights["total_entries"], 1);
    assert_eq!(insights["current_streak"], 0);
}

#[tokio::test]
async fn api_contracts_error_envelopes_patch_immutability_and_trash_collisions() {
    let tmp = TempDir::new().unwrap();
    let app = build_app(test_settings(&tmp)).unwrap();

    // Create Entry
    let created = response_json(
        app.clone()
            .oneshot(json_request(
                Method::POST,
                "/entries",
                &json!({
                    "title": "Contract Check",
                    "summary": "Initial summary.",
                    "mood": "neutral",
                    "tags": ["alpha", "beta", "gamma"],
                    "action_items": ["Check parity"],
                    "raw_transcript": "Immutable transcript.",
                    "audio_duration_seconds": 19.5,
                    "prompt": "What are you grateful for today?"
                }),
            ))
            .await
            .unwrap(),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();

    // Non-UUID path parameter -> 422 VALIDATION_ERROR with stable error envelope
    let bad_uuid_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/entries/not-a-uuid")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_uuid_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_uuid_body = response_json(bad_uuid_resp).await;
    assert_eq!(bad_uuid_body["error"]["code"], "VALIDATION_ERROR");
    assert_eq!(bad_uuid_body["error"]["retryable"], false);
    assert!(!bad_uuid_body["error"]["fields"].as_array().unwrap().is_empty());

    // Every immutable/forbidden field rejected on PATCH
    for forbidden in [
        json!({ "raw_transcript": "changed" }),
        json!({ "id": Uuid::new_v4().to_string() }),
        json!({ "created_at": "2026-01-01T00:00:00Z" }),
        json!({ "audio_duration_seconds": 99.0 }),
        json!({ "edited_at": "2026-01-01T00:00:00Z" }),
        json!({ "prompt": "different prompt" }),
        json!({ "title": null }),
    ] {
        let resp = app
            .clone()
            .oneshot(json_request(
                Method::PATCH,
                &format!("/entries/{id}"),
                &forbidden,
            ))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "expected 422 for forbidden patch: {forbidden}"
        );
    }

    // First PATCH sets edited_at; second PATCH preserves original edited_at
    let first_patch = response_json(
        app.clone()
            .oneshot(json_request(
                Method::PATCH,
                &format!("/entries/{id}"),
                &json!({ "title": "First Edit" }),
            ))
            .await
            .unwrap(),
    )
    .await;
    let first_edited_at = first_patch["edited_at"].as_str().unwrap().to_string();

    let second_patch = response_json(
        app.clone()
            .oneshot(json_request(
                Method::PATCH,
                &format!("/entries/{id}"),
                &json!({ "title": "Second Edit" }),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(second_patch["edited_at"], first_edited_at);

    // Pre-populate .trash with the same filename to verify collision-safe numbered trash naming
    let entry_filename = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .find(|name| name.ends_with(".json"))
        .unwrap();
    fs::write(tmp.path().join(".trash").join(&entry_filename), "{}\n").unwrap();

    let del_resp = app
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/entries/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);

    let trashed_files: Vec<String> = fs::read_dir(tmp.path().join(".trash"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| name.ends_with(".json"))
        .collect();
    assert_eq!(trashed_files.len(), 2);
    assert!(trashed_files.iter().any(|name| name.ends_with("_1.json")));
}

#[tokio::test]
async fn exports_match_legacy_python_formats_and_exclude_trash() {
    let tmp = TempDir::new().unwrap();
    fs::create_dir_all(tmp.path().join(".trash")).unwrap();

    // Two entries sharing the exact same created_at to verify UUID tie-breaker ordering
    let shared_time = Utc.with_ymd_and_hms(2026, 4, 15, 22, 0, 0).unwrap();
    let id_a = Uuid::parse_str("00000001-1111-4111-8111-111111111111").unwrap();
    let id_b = Uuid::parse_str("00000002-2222-4222-8222-222222222222").unwrap();

    for (id, title, mood) in [
        (id_b, "Second Tie Entry", "hopeful"),
        (id_a, "First Tie Entry", "grateful"),
    ] {
        let payload = json!({
            "id": id.to_string(),
            "created_at": shared_time.to_rfc3339(),
            "edited_at": null,
            "title": title,
            "summary": format!("Summary for {title}."),
            "raw_transcript": format!("Transcript for {title}."),
            "mood": mood,
            "tags": ["export", "parity", "test"],
            "action_items": ["Verify backup"],
            "audio_duration_seconds": 25.0,
            "prompt": "What felt meaningful today?"
        });
        fs::write(
            tmp.path()
                .join(format!("2026-04-15_entry_{}.json", &id.to_string()[..8])),
            serde_json::to_string_pretty(&payload).unwrap() + "\n",
        )
        .unwrap();
    }

    // Trashed entry must not appear in exports
    let trashed_id = Uuid::new_v4();
    fs::write(
        tmp.path().join(".trash").join("2026-04-15_deleted_deadbeef.json"),
        serde_json::to_string_pretty(&json!({
            "id": trashed_id.to_string(),
            "created_at": shared_time.to_rfc3339(),
            "edited_at": null,
            "title": "Deleted Secret",
            "summary": "Must never be exported.",
            "raw_transcript": "Secret.",
            "mood": "sad",
            "tags": ["a", "b", "c"],
            "action_items": [],
            "audio_duration_seconds": 10.0
        }))
        .unwrap(),
    )
    .unwrap();

    let app = build_app(test_settings(&tmp)).unwrap();

    // 1. Bulk JSON export
    let json_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/export?format=json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(json_resp.status(), StatusCode::OK);
    assert!(
        json_resp
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    assert!(
        json_resp
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("nightly-journal-export.json")
    );
    let export_json = response_json(json_resp).await;
    assert_eq!(export_json["schema_version"], 2);
    assert_eq!(export_json["entry_count"], 2);
    let exported_ids: Vec<&str> = export_json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(exported_ids, vec![id_a.to_string(), id_b.to_string()]);
    assert!(export_json["entries"][0]["journal_day"].as_str().is_some());
    assert_eq!(export_json["entries"][0]["valence"], 1);

    // 2. Bulk Markdown export
    let md_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/export?format=markdown")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(md_resp.status(), StatusCode::OK);
    assert_eq!(
        md_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/markdown; charset=utf-8"
    );
    let md_text = String::from_utf8(response_bytes(md_resp).await).unwrap();
    assert!(md_text.contains("# First Tie Entry"));
    assert!(md_text.contains("# Second Tie Entry"));
    assert!(md_text.contains("\n---\n"));
    assert!(md_text.contains("What felt meaningful today?"));
    assert!(!md_text.contains("Deleted Secret"));

    // 3. Bulk ZIP export
    let zip_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/export?format=zip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(zip_resp.status(), StatusCode::OK);
    assert_eq!(
        zip_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/zip"
    );
    let zip_bytes = response_bytes(zip_resp).await;
    assert!(zip_bytes.starts_with(b"PK\x03\x04"));

    // 4. Single-entry exports: markdown, json, text, pdf
    for (fmt, expected_ct_prefix, expected_ext) in [
        ("markdown", "text/markdown", ".md"),
        ("json", "application/json", ".json"),
        ("text", "text/plain", ".txt"),
        ("pdf", "application/pdf", ".pdf"),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/entries/{id_a}/export?format={fmt}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "format {fmt} failed");
        assert!(
            resp.headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(expected_ct_prefix)
        );
        let disp = resp
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(
            disp.contains(&format!("_first-tie-entry_00000001{expected_ext}")),
            "unexpected disposition for {fmt}: {disp}"
        );
        let bytes = response_bytes(resp).await;
        if fmt == "pdf" {
            assert!(bytes.starts_with(b"%PDF-1.4\n"));
        } else if fmt == "markdown" {
            let text = String::from_utf8(bytes).unwrap();
            assert!(text.starts_with("---\n"));
            assert!(text.contains(&format!("id: {id_a}")));
            assert!(text.contains("# First Tie Entry"));
        }
    }

    // 5. Invalid format returns 422 VALIDATION_ERROR
    let bad_fmt_resp = app
        .oneshot(
            Request::builder()
                .uri("/export?format=docx")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_fmt_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_fmt_body = response_json(bad_fmt_resp).await;
    assert_eq!(bad_fmt_body["error"]["code"], "VALIDATION_ERROR");
}

#[tokio::test]
async fn bulk_exports_include_prompts_and_saved_weekly_reviews_but_never_trash() {
    use std::io::Read;

    let tmp = TempDir::new().unwrap();
    fs::create_dir_all(tmp.path().join(".trash")).unwrap();
    let weekly_dir = tmp.path().join(".weekly-reviews");
    fs::create_dir_all(weekly_dir.join(".trash")).unwrap();

    let entry_id = Uuid::parse_str("0000000a-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap();
    let entry_created = Local
        .with_ymd_and_hms(2026, 5, 6, 21, 0, 0)
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let entry_json = json!({
        "id": entry_id.to_string(),
        "created_at": entry_created.to_rfc3339(),
        "edited_at": null,
        "title": "Prompted Entry",
        "summary": "Answered the evening prompt.",
        "raw_transcript": "I am grateful for the quiet morning.",
        "mood": "grateful",
        "tags": ["morning", "gratitude", "quiet"],
        "action_items": [],
        "audio_duration_seconds": 12.0,
        "prompt": "What are you grateful for?"
    });
    fs::write(
        tmp.path().join("2026-05-06_prompted-entry_0000000a.json"),
        serde_json::to_string_pretty(&entry_json).unwrap() + "\n",
    )
    .unwrap();

    let review = |id: &str, week_start: &str, week_end: &str, title: &str| {
        json!({
            "id": id,
            "week_start": week_start,
            "week_end": week_end,
            "generated_at": "2026-05-11T09:00:00Z",
            "is_model_interpretation": true,
            "interpretation_label": "Model interpretation",
            "title": title,
            "overview": "A grateful, unhurried week.",
            "themes": ["gratitude"],
            "highlights": [],
            "open_threads": [],
            "source_entry_ids": [entry_id.to_string()],
            "source_entry_count": 1,
            "source_fingerprint": "fixture",
            "outdated": false,
            "outdated_at": null
        })
    };
    fs::write(
        weekly_dir.join("2026-05-04.json"),
        serde_json::to_string_pretty(&review(
            "0000000b-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "2026-05-04",
            "2026-05-10",
            "Saved Weekly Review",
        ))
        .unwrap()
            + "\n",
    )
    .unwrap();
    fs::write(
        weekly_dir.join(".trash").join("2026-04-27.json"),
        serde_json::to_string_pretty(&review(
            "0000000c-cccc-4ccc-8ccc-cccccccccccc",
            "2026-04-27",
            "2026-05-03",
            "Trashed Weekly Review",
        ))
        .unwrap()
            + "\n",
    )
    .unwrap();

    let app = build_app(test_settings(&tmp)).unwrap();
    let get = |uri: &str| {
        Request::builder()
            .uri(uri.to_string())
            .body(Body::empty())
            .unwrap()
    };

    // JSON
    let export_json =
        response_json(app.clone().oneshot(get("/export?format=json")).await.unwrap()).await;
    assert_eq!(export_json["schema_version"], 2);
    assert_eq!(export_json["entries"][0]["prompt"], "What are you grateful for?");
    assert_eq!(
        export_json["entries"][0]["raw_transcript"],
        "I am grateful for the quiet morning."
    );
    assert_eq!(export_json["weekly_review_count"], 1);
    assert_eq!(export_json["weekly_reviews"][0]["title"], "Saved Weekly Review");
    assert_eq!(export_json["weekly_reviews"][0]["is_model_interpretation"], true);

    // Markdown
    let md = String::from_utf8(response_bytes(
        app.clone().oneshot(get("/export?format=markdown")).await.unwrap(),
    )
    .await)
    .unwrap();
    assert!(md.contains("## Prompt\n\nWhat are you grateful for?"));
    assert!(md.contains("## Transcript\n\nI am grateful for the quiet morning."));
    assert!(md.contains("# Weekly Reviews"));
    assert!(md.contains("## Saved Weekly Review"));
    assert!(md.contains("> **Model interpretation**"));
    assert!(!md.contains("Trashed Weekly Review"));

    // ZIP
    let zip_bytes =
        response_bytes(app.clone().oneshot(get("/export?format=zip")).await.unwrap()).await;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).unwrap();
    let names: Vec<String> = archive.file_names().map(str::to_string).collect();
    assert_eq!(names.len(), 2, "unexpected ZIP contents: {names:?}");
    let mut review_md = String::new();
    archive
        .by_name("weekly-reviews/2026-05-04_weekly-review.md")
        .unwrap()
        .read_to_string(&mut review_md)
        .unwrap();
    assert!(review_md.contains("is_model_interpretation: true"));
    assert!(review_md.contains("# Saved Weekly Review"));

    // Single-Entry text and PDF carry the Prompt without altering the Transcript
    let txt = String::from_utf8(response_bytes(
        app.clone()
            .oneshot(get(&format!("/entries/{entry_id}/export?format=text")))
            .await
            .unwrap(),
    )
    .await)
    .unwrap();
    assert!(txt.contains("Prompt\nWhat are you grateful for?"));
    assert!(txt.ends_with("Transcript\nI am grateful for the quiet morning.\n"));

    let pdf = response_bytes(
        app.oneshot(get(&format!("/entries/{entry_id}/export?format=pdf")))
            .await
            .unwrap(),
    )
    .await;
    let pdf = String::from_utf8_lossy(&pdf);
    assert!(pdf.contains("(What are you grateful for?) Tj"));
    assert!(pdf.contains("(I am grateful for the quiet morning.) Tj"));
}
