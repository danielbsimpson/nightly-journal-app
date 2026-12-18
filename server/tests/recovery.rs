use std::fs;

use axum::body::Body;
use axum::http::{Method, Request, header};
use http_body_util::BodyExt;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::build_app_with_clock;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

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

fn start(tmp: &TempDir) -> axum::Router {
    build_app_with_clock(
        Settings {
            journals_dir: tmp.path().into(),
            ..Settings::default()
        },
        std::sync::Arc::new(chrono::Utc::now),
    )
    .unwrap()
}

async fn call(app: &axum::Router, method: Method, path: &str, data: Value, status: u16) -> Value {
    let resp = app
        .clone()
        .oneshot(json_request(method, path, &data))
        .await
        .unwrap();
    let actual = resp.status();
    let body = response_json(resp).await;
    assert_eq!(actual, status, "{path} {body}");
    body
}

async fn get(app: &axum::Router, path: &str) -> Value {
    call(app, Method::GET, path, Value::Null, 200).await
}

async fn post(app: &axum::Router, path: &str, data: Value) -> Value {
    call(app, Method::POST, path, data, 200).await
}

fn password() -> Value {
    json!({"passphrase":"a long test passphrase for recovery"})
}

async fn create(app: &axum::Router) -> Value {
    let entry = json!({
        "title":"Reflection", "summary":"Day", "raw_transcript":"verbatim",
        "mood":"neutral", "tags":["rest","work","home"], "action_items":[],
        "audio_duration_seconds":12.0, "prompt":"What changed?"
    });
    call(app, Method::POST, "/entries", entry, 201).await
}

#[tokio::test]
async fn trash_survives_restart_and_protects_existing_writing() {
    for encrypted in [false, true] {
        let tmp = TempDir::new().unwrap();
        let app = start(&tmp);
        if encrypted {
            post(&app, "/admin/api/encryption/enable", password()).await;
        }
        let entry = create(&app).await;
        let id = entry["id"].as_str().unwrap();
        let path = format!("/entries/{id}");
        let restore = format!("/trash/{id}/restore");
        let original = get(&app, &path).await;
        call(&app, Method::DELETE, &path, Value::Null, 200).await;
        assert_eq!(get(&app, "/entries?q=Reflection").await, json!([]));
        assert_eq!(get(&app, "/insights").await["total_entries"], 0);
        assert_eq!(get(&app, "/export?format=json").await["entries"], json!([]));
        let app = start(&tmp);
        if encrypted {
            call(&app, Method::GET, "/trash", Value::Null, 423).await;
            call(&app, Method::POST, &restore, Value::Null, 423).await;
            post(&app, "/vault/unlock", password()).await;
        }
        assert_eq!(get(&app, "/trash").await[0]["id"], id);
        let file = fs::read_dir(tmp.path().join(".trash"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let conflict = tmp
            .path()
            .join(if encrypted { "copy.enc" } else { "copy.json" });
        fs::copy(file.path(), &conflict).unwrap();
        call(&app, Method::POST, &restore, Value::Null, 409).await;
        fs::remove_file(conflict).unwrap();
        post(&app, &restore, Value::Null).await;
        assert_eq!(get(&app, "/trash").await, json!([]));
        assert_eq!(get(&app, &path).await, original);
        assert_eq!(get(&app, "/entries?q=Reflection").await[0]["id"], id);
        assert_eq!(get(&app, "/insights").await["total_entries"], 1);
    }
}

const IMPORT: &str = "/admin/api/import";
async fn backup() -> Value {
    let tmp = TempDir::new().unwrap();
    let app = start(&tmp);
    create(&app).await;
    let mut data = get(&app, "/export").await;
    data["entries"][0]["journal_day"] = json!("2020-01-01");
    data["weekly_review_count"] = json!(1);
    data["weekly_reviews"] = json!([{
        "id":uuid::Uuid::new_v4(), "week_start":"2026-06-08", "week_end":"2026-06-14",
        "generated_at":"2026-06-16T00:00:00Z", "title":"Reflections", "overview":"Busy week",
        "themes":["rest"], "source_entry_ids":[data["entries"][0]["id"]], "source_entry_count":1,
        "source_fingerprint":"a".repeat(64), "outdated":false, "outdated_at":null,
        "highlights":[], "open_threads":[], "is_model_interpretation":true,
        "interpretation_label":"Model interpretation"
    }]);
    data
}

#[tokio::test]
async fn confirmed_restore_round_trips_and_recomputes_dates() {
    for encrypted in [false, true] {
        let tmp = TempDir::new().unwrap();
        let app = start(&tmp);
        if encrypted {
            post(&app, "/admin/api/encryption/enable", password()).await;
        }
        let mut request = json!({"mode":"restore","backup":backup().await});
        let preview = post(&app, IMPORT, request.clone()).await;
        assert_eq!(preview["entries"]["new"], 1);
        assert_eq!(preview["weekly_reviews"]["new"], 1);
        assert_eq!(get(&app, "/entries").await, json!([]));
        request["confirm"] = preview["token"].clone();
        assert_eq!(post(&app, IMPORT, request.clone()).await["applied"], 2);
        call(&app, Method::POST, IMPORT, request.clone(), 409).await;
        let app = start(&tmp);
        if encrypted {
            call(&app, Method::POST, IMPORT, request.clone(), 423).await;
            post(&app, "/vault/unlock", password()).await;
        }
        let data = get(&app, "/export").await;
        let original = &request["backup"];
        assert_ne!(data["entries"][0]["journal_day"], "2020-01-01");
        for field in ["prompt", "id", "raw_transcript", "created_at"] {
            assert_eq!(data["entries"][0][field], original["entries"][0][field]);
        }
        assert_eq!(data["weekly_reviews"][0]["outdated"], true);
        assert_eq!(
            data["weekly_reviews"][0]["id"],
            original["weekly_reviews"][0]["id"]
        );
        assert_eq!(
            data["weekly_reviews"][0]["source_entry_ids"][0],
            data["entries"][0]["id"]
        );
        assert_eq!(
            get(&app, "/entries?q=Reflection").await[0]["id"],
            data["entries"][0]["id"]
        );
        assert_eq!(get(&app, "/insights").await["total_entries"], 1);
    }
}

async fn confirm(app: &axum::Router, mut request: Value) -> Value {
    let plan = post(app, IMPORT, request.clone()).await;
    request["confirm"] = plan["token"].clone();
    post(app, IMPORT, request).await
}

#[tokio::test]
async fn merge_skips_conflicts_including_source_links_and_is_repeatable() {
    let tmp = TempDir::new().unwrap();
    let app = start(&tmp);
    post(&app, "/admin/api/encryption/enable", password()).await;
    let mut data = backup().await;
    confirm(&app, json!({"mode":"restore","backup":data})).await;
    get(&app, "/export").await;
    let duplicate = json!({"mode":"merge","backup":data});
    let plan = post(&app, IMPORT, duplicate.clone()).await;
    assert_eq!(plan["entries"]["identical"], 1);
    assert_eq!(plan["weekly_reviews"]["identical"], 1);
    assert_eq!(confirm(&app, duplicate).await["skipped"], 2);
    data["entries"][0]["raw_transcript"] = json!("conflicting");
    let extra = backup().await;
    data["entries"]
        .as_array_mut()
        .unwrap()
        .push(extra["entries"][0].clone());
    data["entry_count"] = json!(2);
    data["weekly_reviews"][0]["id"] = json!(uuid::Uuid::new_v4());
    let mut linked = data["weekly_reviews"][0].clone();
    linked["id"] = json!(uuid::Uuid::new_v4());
    linked["week_start"] = json!("2026-06-15");
    linked["week_end"] = json!("2026-06-21");
    data["weekly_reviews"].as_array_mut().unwrap().push(linked);
    data["weekly_review_count"] = json!(2);
    let request = json!({"mode":"merge","backup":data});
    let plan = post(&app, IMPORT, request.clone()).await;
    assert_eq!(plan["entries"]["conflicting"], 1);
    assert_eq!(plan["weekly_reviews"]["conflicting"], 2);
    assert_eq!(get(&app, "/insights").await["total_entries"], 1);
    let report = confirm(&app, request.clone()).await;
    assert_eq!(report["applied"], 1);
    assert_eq!(report["skipped"], 3);
    assert_eq!(confirm(&app, request).await["applied"], 0);
    assert_eq!(get(&app, "/insights").await["total_entries"], 2);
    assert_eq!(
        get(&app, "/export").await["entries"][0]["raw_transcript"],
        "verbatim"
    );
}

#[tokio::test]
async fn invalid_stale_and_failed_imports_leave_no_writing() {
    let tmp = TempDir::new().unwrap();
    let app = start(&tmp);
    let data = backup().await;
    for (pointer, bad) in [
        (
            "/weekly_reviews/0/source_entry_ids/0",
            data["weekly_reviews"][0]["id"].clone(),
        ),
        ("/schema_version", json!(1)),
        ("/entries/0/created_at", json!("tomorrow")),
        ("/entries/0/id", json!("broken")),
        ("/weekly_reviews/0/week_start", json!("2026-06-09")),
        ("/entries/0/raw_transcript", json!("")),
    ] {
        let mut malformed = data.clone();
        *malformed.pointer_mut(pointer).unwrap() = bad;
        call(
            &app,
            Method::POST,
            IMPORT,
            json!({"mode":"restore","backup":malformed}),
            422,
        )
        .await;
    }
    let mut request = json!({"mode":"restore","backup":data});
    request["confirm"] = post(&app, IMPORT, request.clone()).await["token"].clone();
    request["backup"]["entries"][0]["title"] = json!("changed");
    call(&app, Method::POST, IMPORT, request, 409).await;

    // Two distinct UUIDs that would create the same filename.
    let mut collision = data.clone();
    let mut second = data["entries"][0].clone();
    second["id"] = json!(format!(
        "{}-1111-4111-8111-111111111111",
        &second["id"].as_str().unwrap()[..8]
    ));
    collision["entries"].as_array_mut().unwrap().push(second);
    collision["entry_count"] = json!(2);
    let mut request = json!({"mode":"restore","backup":collision});
    request["confirm"] = post(&app, IMPORT, request.clone()).await["token"].clone();
    call(&app, Method::POST, IMPORT, request, 500).await;
    assert_eq!(get(&start(&tmp), "/entries").await, json!([]));
}

#[tokio::test]
async fn restart_rolls_back_partially_published_files_only() {
    let tmp = TempDir::new().unwrap();
    let app = start(&tmp);
    let first = create(&app).await;
    let empty = tmp.path().join(".journal-import-complete");
    fs::create_dir(&empty).unwrap();
    let _ = start(&tmp);
    let pending = tmp.path().join(".journal-import-pending");
    fs::create_dir(&pending).unwrap();
    fs::write(pending.join(".transaction"), "journal-v2").unwrap();
    let existing = fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .find(|f| f.path().extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    fs::copy(existing.path(), pending.join(existing.file_name())).unwrap();
    fs::write(
        pending.join("partial.json"),
        backup().await["entries"][0].to_string(),
    )
    .unwrap();
    fs::hard_link(
        pending.join("partial.json"),
        tmp.path().join("partial.json"),
    )
    .unwrap();
    // A failed rollback that left a pending transaction must block migration.
    call(
        &app,
        Method::POST,
        "/admin/api/encryption/enable",
        password(),
        500,
    )
    .await;
    let recovered = start(&tmp);
    let list = get(&recovered, "/entries").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], first["id"]);

    // Deferred cleanup cannot leave plaintext links after enabling encryption.
    fs::create_dir(&empty).unwrap();
    fs::write(empty.join(".transaction"), "journal-v2").unwrap();
    fs::hard_link(existing.path(), empty.join("staged.json")).unwrap();
    post(&recovered, "/admin/api/encryption/enable", password()).await;
    assert!(!empty.exists());
}
