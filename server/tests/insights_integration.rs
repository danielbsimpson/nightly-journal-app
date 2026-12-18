use std::fs;
use std::path::Path;
use std::sync::{Arc, RwLock};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Local, TimeZone, Utc};
use http_body_util::BodyExt;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::build_app_with_clock;
use serde_json::{Value, json};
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
    mood: &str,
    tags: &[&str],
    raw_transcript: &str,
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
        "summary": "A calm reflection on the day.",
        "mood": mood,
        "tags": tags,
        "action_items": [],
        "raw_transcript": raw_transcript,
        "audio_duration_seconds": 30.0
    });
    fs::write(
        dir.join(filename),
        serde_json::to_string_pretty(&payload).unwrap(),
    )
    .unwrap();
    id
}

fn test_settings(dir: &TempDir, day_boundary_hour: u32) -> Settings {
    Settings {
        journals_dir: dir.path().to_path_buf(),
        day_boundary_hour,
        ..Settings::default()
    }
}

#[tokio::test]
async fn insights_returns_zeroed_aggregates_for_empty_journal() {
    let tmp = TempDir::new().unwrap();
    let now = local_utc(2026, 6, 15, 20, 0);
    let app = build_app_with_clock(test_settings(&tmp, 4), Arc::new(move || now)).unwrap();

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/insights")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let body = response_json(resp).await;
    assert_eq!(
        body,
        json!({
            "total_entries": 0,
            "total_words": 0,
            "current_streak": 0,
            "current_journal_day": "2026-06-15",
            "mood_over_time": [],
            "frequent_tags": []
        })
    );
}

#[tokio::test]
async fn insights_aggregates_mood_valence_tags_and_word_counts() {
    let tmp = TempDir::new().unwrap();
    let now = local_utc(2026, 6, 15, 22, 0);

    // Deliberately write out of chronological order to verify chronological sorting.
    let id_day3 = write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 15, 21, 0),
        "Grateful Evening",
        "grateful",
        &["family", "rest", "work"],
        "One two three four five.",
    );
    let id_day1 = write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 13, 21, 0),
        "Anxious Start",
        "anxious",
        &["work", "focus", "sleep"],
        "Alpha beta gamma.",
    );
    let id_day2 = write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 14, 21, 0),
        "Quiet Reflection",
        "reflective",
        &["work", "rest", "walk"],
        "Ten   eleven\ntwelve thirteen.",
    );

    let app = build_app_with_clock(test_settings(&tmp, 4), Arc::new(move || now)).unwrap();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/insights")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let body = response_json(resp).await;
    assert_eq!(body["total_entries"], 3);
    assert_eq!(body["total_words"], 12);
    assert_eq!(body["current_streak"], 3);
    assert_eq!(body["current_journal_day"], "2026-06-15");

    let points: Vec<(String, String, String, i64, String)> = body["mood_over_time"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["entry_id"].as_str().unwrap().to_string(),
                p["journal_day"].as_str().unwrap().to_string(),
                p["mood"].as_str().unwrap().to_string(),
                p["valence"].as_i64().unwrap(),
                p["title"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        points,
        vec![
            (
                id_day1.to_string(),
                "2026-06-13".to_string(),
                "anxious".to_string(),
                -1,
                "Anxious Start".to_string(),
            ),
            (
                id_day2.to_string(),
                "2026-06-14".to_string(),
                "reflective".to_string(),
                0,
                "Quiet Reflection".to_string(),
            ),
            (
                id_day3.to_string(),
                "2026-06-15".to_string(),
                "grateful".to_string(),
                1,
                "Grateful Evening".to_string(),
            ),
        ]
    );

    // Frequent tags ordered by count descending, then alphabetically.
    assert_eq!(
        body["frequent_tags"],
        json!([
            { "tag": "work", "count": 3 },
            { "tag": "rest", "count": 2 },
            { "tag": "family", "count": 1 },
            { "tag": "focus", "count": 1 },
            { "tag": "sleep", "count": 1 },
            { "tag": "walk", "count": 1 }
        ])
    );
}

#[tokio::test]
async fn streak_preserves_yesterday_until_current_journal_day_ends() {
    let tmp = TempDir::new().unwrap();

    // Entries on June 13 and June 14 (two Entries on June 14 count as one Journal Day).
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 13, 21, 0),
        "Day One",
        "neutral",
        &["a", "b", "c"],
        "First day words.",
    );
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 14, 19, 0),
        "Day Two Morning",
        "hopeful",
        &["a", "b", "c"],
        "Second day first entry.",
    );
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 14, 23, 0),
        "Day Two Night",
        "excited",
        &["a", "b", "c"],
        "Second day second entry.",
    );

    let clock_state = Arc::new(RwLock::new(local_utc(2026, 6, 15, 9, 0)));
    let clock_reader = Arc::clone(&clock_state);
    let app = build_app_with_clock(
        test_settings(&tmp, 4),
        Arc::new(move || *clock_reader.read().unwrap()),
    )
    .unwrap();

    // Current Journal Day (June 15) has not ended unwritten yet -> streak stays 2.
    let morning = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/insights")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(morning["current_journal_day"], "2026-06-15");
    assert_eq!(morning["current_streak"], 2);

    // Still June 15 Journal Day at 03:30 local time on June 16 (before 04:00 boundary).
    *clock_state.write().unwrap() = local_utc(2026, 6, 16, 3, 30);
    let before_boundary = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/insights")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(before_boundary["current_journal_day"], "2026-06-15");
    assert_eq!(before_boundary["current_streak"], 2);

    // Once 04:00 on June 16 passes, June 15 ended unwritten -> streak resets to 0.
    *clock_state.write().unwrap() = local_utc(2026, 6, 16, 4, 0);
    let after_boundary = response_json(
        app.oneshot(
            Request::builder()
                .uri("/insights")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(after_boundary["current_journal_day"], "2026-06-16");
    assert_eq!(after_boundary["current_streak"], 0);
}

#[tokio::test]
async fn streak_counts_only_consecutive_days_after_a_gap() {
    let tmp = TempDir::new().unwrap();
    let now = local_utc(2026, 6, 15, 22, 0);

    // Gap on June 14 -> streak is only 1 (June 15).
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 13, 21, 0),
        "Before Gap",
        "sad",
        &["a", "b", "c"],
        "Before the gap.",
    );
    write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 15, 21, 0),
        "Today",
        "hopeful",
        &["a", "b", "c"],
        "Back again today.",
    );

    let app = build_app_with_clock(test_settings(&tmp, 4), Arc::new(move || now)).unwrap();
    let body = response_json(
        app.oneshot(
            Request::builder()
                .uri("/insights")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(body["current_streak"], 1);
}

#[tokio::test]
async fn insights_journal_day_boundary_matches_entry_browsing_for_post_midnight_entries() {
    let tmp = TempDir::new().unwrap();

    // 01:30 local time on June 15 belongs to June 14 under a 04:00 boundary,
    // and to June 15 under a 00:00 boundary.
    let late_night_id = write_entry_fixture(
        tmp.path(),
        local_utc(2026, 6, 15, 1, 30),
        "Late Night Thought",
        "reflective",
        &["night", "sleep", "ideas"],
        "Still awake past midnight.",
    );
    let now = local_utc(2026, 6, 15, 2, 0);

    let app_4am = build_app_with_clock(test_settings(&tmp, 4), Arc::new(move || now)).unwrap();
    let entries_4am = response_json(
        app_4am
            .clone()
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
    let insights_4am = response_json(
        app_4am
            .oneshot(
                Request::builder()
                    .uri("/insights")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;

    assert_eq!(entries_4am[0]["journal_day"], "2026-06-14");
    assert_eq!(insights_4am["current_journal_day"], "2026-06-14");
    assert_eq!(
        insights_4am["mood_over_time"][0]["entry_id"],
        late_night_id.to_string()
    );
    assert_eq!(
        insights_4am["mood_over_time"][0]["journal_day"],
        entries_4am[0]["journal_day"]
    );
    assert_eq!(insights_4am["current_streak"], 1);

    let app_midnight = build_app_with_clock(test_settings(&tmp, 0), Arc::new(move || now)).unwrap();
    let entries_midnight = response_json(
        app_midnight
            .clone()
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
    let insights_midnight = response_json(
        app_midnight
            .oneshot(
                Request::builder()
                    .uri("/insights")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;

    assert_eq!(entries_midnight[0]["journal_day"], "2026-06-15");
    assert_eq!(insights_midnight["current_journal_day"], "2026-06-15");
    assert_eq!(
        insights_midnight["mood_over_time"][0]["journal_day"],
        entries_midnight[0]["journal_day"]
    );
    assert_eq!(insights_midnight["current_streak"], 1);
}

#[tokio::test]
async fn insights_updates_live_on_create_edit_and_delete() {
    let tmp = TempDir::new().unwrap();
    let now = local_utc(2026, 6, 15, 21, 0);
    let app = build_app_with_clock(test_settings(&tmp, 4), Arc::new(move || now)).unwrap();

    let created = response_json(
        app.clone()
            .oneshot(json_request(
                Method::POST,
                "/entries",
                &json!({
                    "title": "Fresh Entry",
                    "summary": "A good start.",
                    "mood": "frustrated",
                    "tags": ["work", "planning", "focus"],
                    "action_items": [],
                    "raw_transcript": "One two three four.",
                    "audio_duration_seconds": 12.0
                }),
            ))
            .await
            .unwrap(),
    )
    .await;
    let id = created["id"].as_str().unwrap();

    let after_create = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/insights")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(after_create["total_entries"], 1);
    assert_eq!(after_create["total_words"], 4);
    assert_eq!(after_create["current_streak"], 1);
    assert_eq!(after_create["mood_over_time"][0]["mood"], "frustrated");
    assert_eq!(after_create["mood_over_time"][0]["valence"], -1);

    let patch_resp = app
        .clone()
        .oneshot(json_request(
            Method::PATCH,
            &format!("/entries/{id}"),
            &json!({
                "mood": "grateful",
                "tags": ["rest", "family", "walk"]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), StatusCode::OK);

    let after_edit = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/insights")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(after_edit["total_entries"], 1);
    assert_eq!(after_edit["total_words"], 4);
    assert_eq!(after_edit["mood_over_time"][0]["mood"], "grateful");
    assert_eq!(after_edit["mood_over_time"][0]["valence"], 1);
    let edited_tags: Vec<&str> = after_edit["frequent_tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["tag"].as_str().unwrap())
        .collect();
    assert_eq!(edited_tags, vec!["family", "rest", "walk"]);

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

    let after_delete = response_json(
        app.oneshot(
            Request::builder()
                .uri("/insights")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(after_delete["total_entries"], 0);
    assert_eq!(after_delete["total_words"], 0);
    assert_eq!(after_delete["current_streak"], 0);
    assert_eq!(after_delete["mood_over_time"], json!([]));
    assert_eq!(after_delete["frequent_tags"], json!([]));
}

#[tokio::test]
async fn inclusive_insights_range_keeps_all_time_streak_across_new_year() {
    let tmp = TempDir::new().unwrap();
    let now = local_utc(2026, 1, 1, 20, 0);
    for time in [
        local_utc(2025, 12, 31, 23, 0),
        local_utc(2026, 1, 1, 5, 0),
        now,
    ] {
        write_entry_fixture(
            tmp.path(),
            time,
            "Day",
            "neutral",
            if time == now {
                &["today", "sun", "moon"]
            } else {
                &["yesterday", "rain", "wind"]
            },
            "one two",
        );
    }
    let app = build_app_with_clock(test_settings(&tmp, 6), Arc::new(move || now)).unwrap();
    for (query, count) in [
        ("?start=2025-12-31&end=2025-12-31", 2),
        ("?days=1", 1),
        ("", 3),
    ] {
        let response = app
            .clone()
            .oneshot(json_request(
                Method::GET,
                &format!("/insights{query}"),
                &Value::Null,
            ))
            .await
            .unwrap();
        let data = response_json(response).await;
        assert_eq!(data["total_entries"], count);
        assert_eq!(data["current_streak"], 2);
        assert_eq!(data["total_words"], count * 2);
        if count == 1 {
            assert_eq!(
                data["range"],
                json!({"start":"2026-01-01","end":"2026-01-01"})
            );
        }
        if count == 2 {
            assert_eq!(
                data["frequent_tags"],
                json!([{"tag":"rain","count":2},{"tag":"wind","count":2},{"tag":"yesterday","count":2}])
            );
        }
    }
    for query in ["start=2026-01-01&end=2025-12-31", "days=0", "start=oops"] {
        assert_eq!(
            app.clone()
                .oneshot(json_request(
                    Method::GET,
                    &format!("/insights?{query}"),
                    &Value::Null
                ))
                .await
                .unwrap()
                .status(),
            422
        );
    }
}
