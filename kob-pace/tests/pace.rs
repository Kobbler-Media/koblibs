use std::time::Duration;

use kob_pace::{Pace, Paused, Rate, SendError, retry_after};
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
use tokio::time::Instant;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const ZERO: Duration = Duration::ZERO;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn says(value: &str) -> HeaderMap {
    HeaderMap::from_iter([(RETRY_AFTER, HeaderValue::from_str(value).unwrap())])
}

async fn time_for(turns: u32, rate: Rate) -> Duration {
    let pace = Pace::default();
    let started = Instant::now();
    let asked: Vec<_> = (0..turns)
        .map(|_| {
            let pace = pace.clone();
            tokio::spawn(async move { pace.turn("busy", rate, ZERO).await })
        })
        .collect();
    for asked in asked {
        asked.await.unwrap().unwrap();
    }
    started.elapsed()
}

#[tokio::test(start_paused = true)]
async fn everyone_shares_the_turns_of_a_service() {
    for (name, turns, rate, took) in [
        ("spaced", 4, Rate::every(secs(2)), secs(6)),
        ("a minute's worth at once", 60, Rate::per_minute(60), ZERO),
        ("then as they come free", 63, Rate::per_minute(60), secs(3)),
        ("unlimited", 500, Rate::UNLIMITED, ZERO),
    ] {
        let elapsed = time_for(turns, rate).await;
        assert!(
            elapsed.abs_diff(took) < Duration::from_millis(20),
            "{name}: {elapsed:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn services_do_not_wait_for_each_other() {
    let pace = Pace::default();
    let started = Instant::now();
    for service in ["a", "b", "c"] {
        pace.turn(service, Rate::every(secs(60)), ZERO)
            .await
            .unwrap();
    }
    pace.refused("a", None);
    pace.turn("d", Rate::every(secs(60)), ZERO).await.unwrap();
    assert_eq!(started.elapsed(), ZERO);
}

#[tokio::test(start_paused = true)]
async fn a_pause_is_waited_out_or_refused_by_how_patient_the_caller_is() {
    let pace = Pace::default();
    pace.refused("s", Some(secs(20)));
    let hasty = pace.turn("s", Rate::UNLIMITED, secs(19)).await;
    assert_eq!(hasty, Err(Paused(secs(20))));

    let started = Instant::now();
    pace.turn("s", Rate::UNLIMITED, secs(20)).await.unwrap();
    assert!(started.elapsed() >= secs(20));
}

#[tokio::test(start_paused = true)]
async fn someone_waiting_for_a_turn_hears_of_a_refusal() {
    let pace = Pace::default();
    let rate = Rate::every(secs(5));
    pace.turn("s", rate, ZERO).await.unwrap();
    let waiting = tokio::spawn({
        let pace = pace.clone();
        async move { pace.turn("s", rate, ZERO).await }
    });
    tokio::time::sleep(secs(1)).await;
    pace.refused("s", Some(secs(100)));
    assert!(waiting.await.unwrap().is_err());
}

#[tokio::test(start_paused = true)]
async fn a_service_that_keeps_refusing_is_left_alone_for_longer() {
    let pace = Pace::default();
    for pause in [30, 60, 120, 240, 480, 960, 1920, 3600, 3600] {
        assert_eq!(pace.refused("s", None), Paused(secs(pause)));
        // Sent before the first refusal, and refused with it.
        assert_eq!(pace.refused("s", None), Paused(secs(pause)));
        tokio::time::advance(secs(pause)).await;
    }
    pace.note("s", StatusCode::OK, &HeaderMap::new());
    assert_eq!(pace.refused("s", None), Paused(secs(30)));
}

#[tokio::test(start_paused = true)]
async fn the_service_is_taken_at_its_word() {
    let pace = Pace::default();
    let refuse = |after: &str| pace.note("s", StatusCode::TOO_MANY_REQUESTS, &says(after));
    assert_eq!(refuse("7"), Some(Paused(secs(7))));
    assert_eq!(refuse("900"), Some(Paused(secs(900))), "asked for more");
    assert_eq!(refuse("1"), Some(Paused(secs(900))), "one asked for less");
    assert_eq!(refuse("999999"), Some(Paused(secs(12 * 3600))));
    assert_eq!(pace.note("s", StatusCode::BAD_GATEWAY, &says("5")), None);
}

#[test]
fn retry_after_is_seconds_or_a_date() {
    let date = |minutes| {
        let at = chrono::Utc::now() + chrono::Duration::minutes(minutes);
        at.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
    };
    assert_eq!(retry_after(&says(" 42 ")), Some(secs(42)));
    let left = retry_after(&says(&date(10))).unwrap();
    assert!((secs(590)..=secs(600)).contains(&left), "{left:?}");
    assert_eq!(retry_after(&says(&date(-10))), Some(ZERO));
    assert_eq!(retry_after(&says("soon")), None);
    assert_eq!(retry_after(&HeaderMap::new()), None);
}

#[tokio::test]
async fn a_refusal_reaches_everyone_who_asks_that_service() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "90"))
        .expect(1)
        .mount(&server)
        .await;
    let client = reqwest::Client::new();
    for _ in 0..3 {
        let request = client.get(server.uri());
        let answer = Pace::shared()
            .send(request, None, Rate::UNLIMITED, ZERO)
            .await;
        assert!(matches!(answer, Err(SendError::Paused(_))), "{answer:?}");
    }
}

#[tokio::test]
async fn a_failed_request_does_not_tell_the_key_in_its_address() {
    let request = reqwest::Client::new().get("http://127.0.0.1:1/key=hunter2/list");
    let answer = Pace::shared()
        .send(request, None, Rate::UNLIMITED, ZERO)
        .await;
    let error = answer.unwrap_err().to_string();
    assert!(!error.contains("hunter2"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_request_waits_out_no_pause_longer_than_its_own_timeout() {
    let request = reqwest::Client::new()
        .get("http://127.0.0.1:1/")
        .timeout(secs(5));
    let pace = Pace::default();
    pace.refused("s", Some(secs(60)));
    let answer = pace
        .send(request, Some("s"), Rate::UNLIMITED, secs(300))
        .await;
    assert!(matches!(answer, Err(SendError::Paused(_))), "{answer:?}");
}

#[test]
fn each_runtime_has_its_own() {
    let runtime = || tokio::runtime::Runtime::new().unwrap();
    let (limited, other) = (runtime(), runtime());
    limited.block_on(async { Pace::shared().refused("s", None) });
    assert!(
        other
            .block_on(async { Pace::shared().paused("s") })
            .is_none()
    );
    assert!(
        limited
            .block_on(async { Pace::shared().paused("s") })
            .is_some()
    );
}
