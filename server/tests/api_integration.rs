use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Local, TimeZone, Utc};
use http_body_util::BodyExt;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::build_app;
use serde_json::{Value, json};
use std::fs;
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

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

fn test_settings(dir: &TempDir) -> Settings {
    Settings {
        journals_dir: dir.path().to_path_buf(),
        day_boundary_hour: 4,
        ..Settings::default()
    }
}

#[tokio::test]
async fn health_and_prompts_return_expected_contracts() {
    let tmp = TempDir::new().unwrap();
    let app = build_app(test_settings(&tmp)).unwrap();

    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let health = response_json(health_resp).await;
    assert_eq!(health["status"], "degraded");
    assert_eq!(health["transcription"]["ready"], false);
    assert!(health["transcription"]["device"].is_null());
    assert_eq!(health["processing"]["ready"], false);

    let prompts_resp = app
        .oneshot(
            Request::builder()
                .uri("/prompts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(prompts_resp.status(), StatusCode::OK);
    let prompts = response_json(prompts_resp).await;
    let list = prompts.as_array().unwrap();
    assert_eq!(list.len(), 8);
    assert_eq!(
        list[0],
        "What moment from today is still lingering with you?"
    );
}

#[tokio::test]
async fn create_and_get_entry_writes_adr0001_filename_and_respects_schema() {
    let tmp = TempDir::new().unwrap();
    let app = build_app(test_settings(&tmp)).unwrap();

    let payload = json!({
        "title": "Quiet Evening Walk!",
        "summary": "Walked around the block and cleared my head.",
        "mood": "grateful",
        "tags": [" Walk ", "Evening", "Health"],
        "action_items": ["Drink more water"],
        "raw_transcript": "I took a quiet evening walk around the block.",
        "audio_duration_seconds": 32.5,
        "prompt": "What moment from today is still lingering with you?"
    });

    let create_resp = app
        .clone()
        .oneshot(json_request(Method::POST, "/entries", &payload))
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created = response_json(create_resp).await;

    let id = created["id"].as_str().unwrap();
    let uuid = Uuid::parse_str(id).unwrap();
    assert_eq!(created["title"], "Quiet Evening Walk!");
    assert_eq!(created["tags"], json!(["walk", "evening", "health"]));
    assert!(created["edited_at"].is_null());
    assert_eq!(
        created["prompt"],
        "What moment from today is still lingering with you?"
    );

    // Verify ADR-0001 filename on disk: YYYY-MM-DD_quiet-evening-walk_<short-id>.json
    let short_id = &id[..8];
    let files: Vec<String> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(files.len(), 1);
    assert!(
        files[0].ends_with(&format!("_quiet-evening-walk_{short_id}.json")),
        "unexpected filename: {}",
        files[0]
    );
    assert!(tmp.path().join(".trash").is_dir());

    // Fetch via GET /entries/{id}
    let get_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{uuid}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::OK);
    let detail = response_json(get_resp).await;
    assert_eq!(detail["id"], id);
    assert_eq!(detail["valence"], 1);
    assert!(detail["journal_day"].as_str().is_some());

    // Unknown UUID returns 404
    let missing_resp = app
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{}", Uuid::new_v4()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);
    let missing = response_json(missing_resp).await;
    assert_eq!(missing["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn existing_python_fixture_loads_and_computes_journal_day_by_boundary_hour() {
    let tmp = TempDir::new().unwrap();
    let entry_id = Uuid::new_v4();
    // 2026-05-10 02:30:00 in local time
    let local_dt = Local
        .with_ymd_and_hms(2026, 5, 10, 2, 30, 0)
        .single()
        .unwrap();
    let utc_dt = local_dt.with_timezone(&Utc);
    let short_id = &entry_id.to_string()[..8];
    let filename = format!(
        "{}_late-night-reflection_{short_id}.json",
        utc_dt.format("%Y-%m-%d")
    );
    let fixture = json!({
        "id": entry_id.to_string(),
        "created_at": utc_dt.to_rfc3339(),
        "edited_at": null,
        "title": "Late Night Reflection",
        "summary": "Wrote after midnight about yesterday.",
        "mood": "reflective",
        "tags": ["night", "journal", "calm"],
        "action_items": [],
        "raw_transcript": "Writing at 2:30am about how today went.",
        "audio_duration_seconds": 18.0
    });
    fs::write(
        tmp.path().join(&filename),
        serde_json::to_string_pretty(&fixture).unwrap(),
    )
    .unwrap();

    // With default DAY_BOUNDARY_HOUR = 4, 02:30 local belongs to 2026-05-09
    let app_b4 = build_app(Settings {
        journals_dir: tmp.path().to_path_buf(),
        day_boundary_hour: 4,
        ..Settings::default()
    })
    .unwrap();
    let resp_b4 = app_b4
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{entry_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_b4.status(), StatusCode::OK);
    let detail_b4 = response_json(resp_b4).await;
    assert_eq!(detail_b4["journal_day"], "2026-05-09");
    assert_eq!(detail_b4["valence"], 0);

    // With DAY_BOUNDARY_HOUR = 2, 02:30 local belongs to 2026-05-10
    let app_b2 = build_app(Settings {
        journals_dir: tmp.path().to_path_buf(),
        day_boundary_hour: 2,
        ..Settings::default()
    })
    .unwrap();
    let resp_b2 = app_b2
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{entry_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_b2.status(), StatusCode::OK);
    let detail_b2 = response_json(resp_b2).await;
    assert_eq!(detail_b2["journal_day"], "2026-05-10");
}

#[tokio::test]
async fn create_entry_rejects_invalid_payloads_with_validation_envelope() {
    let tmp = TempDir::new().unwrap();
    let app = build_app(test_settings(&tmp)).unwrap();

    // Too few tags + blank title
    let bad = json!({
        "title": "   ",
        "summary": "Valid summary",
        "mood": "grateful",
        "tags": ["only-one"],
        "action_items": [],
        "raw_transcript": "Spoken words",
        "audio_duration_seconds": 10.0
    });
    let resp = app
        .clone()
        .oneshot(json_request(Method::POST, "/entries", &bad))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = response_json(resp).await;
    assert_eq!(body["error"]["code"], "VALIDATION_ERROR");
    assert!(body["error"]["fields"].as_array().unwrap().len() >= 2);

    // Unknown extra field rejected
    let extra = json!({
        "title": "Valid",
        "summary": "Valid summary",
        "mood": "grateful",
        "tags": ["one", "two", "three"],
        "action_items": [],
        "raw_transcript": "Spoken words",
        "audio_duration_seconds": 10.0,
        "unexpected_field": true
    });
    let resp_extra = app
        .oneshot(json_request(Method::POST, "/entries", &extra))
        .await
        .unwrap();
    assert_eq!(resp_extra.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

fn write_fixture_entry(
    dir: &std::path::Path,
    created_at: chrono::DateTime<Utc>,
    title: &str,
    summary: &str,
    mood: &str,
    tags: &[&str],
) -> Uuid {
    let id = Uuid::new_v4();
    let short_id = &id.to_string()[..8];
    let filename = format!("{}_fixture_{short_id}.json", created_at.format("%Y-%m-%d"));
    let payload = json!({
        "id": id.to_string(),
        "created_at": created_at.to_rfc3339(),
        "edited_at": null,
        "title": title,
        "summary": summary,
        "mood": mood,
        "tags": tags,
        "action_items": [],
        "raw_transcript": format!("Transcript for {title}"),
        "audio_duration_seconds": 15.0
    });
    fs::write(
        dir.join(filename),
        serde_json::to_string_pretty(&payload).unwrap(),
    )
    .unwrap();
    id
}

#[tokio::test]
async fn list_entries_filters_by_query_mood_tag_and_lists_tags_from_in_memory_index() {
    let tmp = TempDir::new().unwrap();
    fs::create_dir_all(tmp.path().join(".trash")).unwrap();

    let t1 = Utc.with_ymd_and_hms(2026, 6, 1, 20, 0, 0).unwrap();
    let t2 = Utc.with_ymd_and_hms(2026, 6, 2, 21, 0, 0).unwrap();
    let t3 = Utc.with_ymd_and_hms(2026, 6, 3, 22, 0, 0).unwrap();

    let id1 = write_fixture_entry(
        tmp.path(),
        t1,
        "Morning Coffee Walk",
        "Walked to the corner cafe and felt grounded.",
        "grateful",
        &["walk", "coffee", "morning"],
    );
    let id2 = write_fixture_entry(
        tmp.path(),
        t2,
        "Deadline Crunch",
        "Busy sprint at work before the release.",
        "anxious",
        &["work", "release", "focus"],
    );
    let id3 = write_fixture_entry(
        tmp.path(),
        t3,
        "Evening Park Stroll",
        "Long walk after work helped me unwind.",
        "reflective",
        &["walk", "work", "evening"],
    );
    // Trashed entry must be ignored
    write_fixture_entry(
        &tmp.path().join(".trash"),
        t3,
        "Deleted Entry",
        "Should not appear",
        "sad",
        &["trash", "hidden", "ignored"],
    );

    let app = build_app(test_settings(&tmp)).unwrap();

    // Unfiltered: newest-first
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/entries")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let list = response_json(resp).await;
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![id3.to_string(), id2.to_string(), id1.to_string()]);

    // Filter by query (title + summary multi-term)
    let resp_q = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/entries?q=walk%20unwind")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_q.status(), StatusCode::OK);
    let q_list = response_json(resp_q).await;
    assert_eq!(q_list.as_array().unwrap().len(), 1);
    assert_eq!(q_list[0]["id"], id3.to_string());

    // Filter by mood
    let resp_mood = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/entries?mood=anxious")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_mood.status(), StatusCode::OK);
    let mood_list = response_json(resp_mood).await;
    assert_eq!(mood_list.as_array().unwrap().len(), 1);
    assert_eq!(mood_list[0]["id"], id2.to_string());

    // Filter by tag + mood combined
    let resp_combo = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/entries?tag=walk&mood=grateful")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_combo.status(), StatusCode::OK);
    let combo_list = response_json(resp_combo).await;
    assert_eq!(combo_list.as_array().unwrap().len(), 1);
    assert_eq!(combo_list[0]["id"], id1.to_string());

    // Invalid mood returns 422
    let resp_bad_mood = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/entries?mood=furious")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_bad_mood.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // GET /tags ordered by frequency desc, then alpha
    let resp_tags = app
        .oneshot(Request::builder().uri("/tags").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp_tags.status(), StatusCode::OK);
    let tags = response_json(resp_tags).await;
    let tag_list: Vec<&str> = tags
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    // "walk" (2) and "work" (2) come first alphabetically, then count-1 tags
    assert_eq!(&tag_list[..2], &["walk", "work"]);
    assert!(!tag_list.contains(&"trash"));
}

#[tokio::test]
async fn patch_entry_updates_derived_fields_keeps_transcript_immutable_and_preserves_filename() {
    let tmp = TempDir::new().unwrap();
    let app = build_app(test_settings(&tmp)).unwrap();

    let create_payload = json!({
        "title": "Original Title",
        "summary": "Original summary.",
        "mood": "neutral",
        "tags": ["one", "two", "three"],
        "action_items": ["Initial task"],
        "raw_transcript": "Verbatim words that must never change.",
        "audio_duration_seconds": 22.0
    });
    let created = response_json(
        app.clone()
            .oneshot(json_request(Method::POST, "/entries", &create_payload))
            .await
            .unwrap(),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();

    let before_files: Vec<String> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(before_files.len(), 1);
    let original_filename = before_files[0].clone();

    // Attempt to mutate raw_transcript must be rejected with 422
    let bad_patch = json!({ "raw_transcript": "Tampered transcript" });
    let bad_resp = app
        .clone()
        .oneshot(json_request(
            Method::PATCH,
            &format!("/entries/{id}"),
            &bad_patch,
        ))
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Empty patch rejected with 422
    let empty_resp = app
        .clone()
        .oneshot(json_request(
            Method::PATCH,
            &format!("/entries/{id}"),
            &json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(empty_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Valid edit of derived fields
    let patch_payload = json!({
        "title": "Completely Renamed Title",
        "summary": "Updated summary text.",
        "mood": "hopeful",
        "tags": ["Updated", "Focus", "Growth"],
        "action_items": ["Follow up tomorrow"]
    });
    let patch_resp = app
        .clone()
        .oneshot(json_request(
            Method::PATCH,
            &format!("/entries/{id}"),
            &patch_payload,
        ))
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), StatusCode::OK);
    let updated = response_json(patch_resp).await;
    assert_eq!(updated["title"], "Completely Renamed Title");
    assert_eq!(updated["summary"], "Updated summary text.");
    assert_eq!(updated["mood"], "hopeful");
    assert_eq!(updated["valence"], 1);
    assert_eq!(updated["tags"], json!(["updated", "focus", "growth"]));
    assert_eq!(updated["action_items"], json!(["Follow up tomorrow"]));
    assert_eq!(
        updated["raw_transcript"],
        "Verbatim words that must never change."
    );
    assert!(updated["edited_at"].as_str().is_some());

    // ADR-0001: filename on disk must NOT change
    let after_files: Vec<String> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(after_files, vec![original_filename]);

    // In-memory index reflects the edit
    let list_resp = app
        .oneshot(
            Request::builder()
                .uri("/entries?mood=hopeful&tag=growth")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let list = response_json(list_resp).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["title"], "Completely Renamed Title");
}

#[tokio::test]
async fn delete_entry_moves_file_to_trash_and_removes_from_index() {
    let tmp = TempDir::new().unwrap();

    let id = write_fixture_entry(
        tmp.path(),
        Utc::now(),
        "To Be Deleted",
        "Moving this entry to trash.",
        "sad",
        &["alpha", "beta", "gamma"],
    );
    // Rebuild app so startup indexes the fixture
    let app = build_app(test_settings(&tmp)).unwrap();

    let del_resp = app
        .clone()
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
    let del_body = response_json(del_resp).await;
    assert_eq!(del_body["id"], id.to_string());
    assert_eq!(del_body["status"], "deleted");

    // Top-level directory has no .json files; .trash has 1 .json file
    let top_json: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    assert!(top_json.is_empty());

    let trashed_json: Vec<_> = fs::read_dir(tmp.path().join(".trash"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    assert_eq!(trashed_json.len(), 1);

    // Entry is gone from index and GET /entries/{id}
    let list = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/entries")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(list.as_array().unwrap().is_empty());

    let get_resp = app
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn embedded_ios_pwa_assets_manifest_and_icons_are_served() {
    let tmp = TempDir::new().unwrap();
    let app = build_app(test_settings(&tmp)).unwrap();

    // Index HTML with iOS PWA meta tags
    let index_resp = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(index_resp.status(), StatusCode::OK);
    let html_bytes = index_resp.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8(html_bytes.to_vec()).unwrap();
    assert!(html.contains("apple-mobile-web-app-capable"));
    assert!(html.contains("apple-mobile-web-app-status-bar-style"));
    assert!(html.contains("viewport-fit=cover"));
    assert!(html.contains("rel=\"manifest\""));
    assert!(html.contains("rel=\"apple-touch-icon\""));
    assert!(html.contains("rel=\"icon\""));

    // Manifest JSON
    let manifest_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/manifest.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(manifest_resp.status(), StatusCode::OK);
    let manifest = response_json(manifest_resp).await;
    assert_eq!(manifest["display"], "standalone");
    assert_eq!(manifest["start_url"], "/");
    assert!(manifest["icons"].as_array().unwrap().len() >= 2);

    // Valid PNG touch icons, plus /favicon.ico for clients that ignore <link rel="icon">
    for icon_path in [
        "/favicon.ico",
        "/icons/apple-touch-icon.png",
        "/icons/icon-192.png",
        "/icons/icon-512.png",
    ] {
        let icon_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(icon_path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(icon_resp.status(), StatusCode::OK, "missing {icon_path}");
        let bytes = icon_resp.into_body().collect().await.unwrap().to_bytes();
        assert!(
            bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
            "{icon_path} is not a valid PNG"
        );
    }

    // CSS with safe-area insets
    let css_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/style.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(css_resp.status(), StatusCode::OK);
    let css = String::from_utf8(
        css_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(css.contains("safe-area-inset-bottom"));

    // ES module entrypoint
    let js_resp = app
        .oneshot(
            Request::builder()
                .uri("/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(js_resp.status(), StatusCode::OK);
}
