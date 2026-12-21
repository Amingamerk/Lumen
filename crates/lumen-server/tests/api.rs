use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use lumen_core::secrets::fake::MemoryStore;
use lumen_server::app::router;
use lumen_server::auth::{Credential, SecretStoreAuth, token};
use serde_json::Value;
use tower::ServiceExt;

fn app(configured: bool) -> Router {
    let auth = SecretStoreAuth::new(Arc::new(MemoryStore::default()));
    if configured {
        auth.save(&Credential {
            username: "amin".into(),
            password: "sesame".into(),
        })
        .unwrap();
    }
    router(Arc::new(auth))
}

async fn send(app: Router, request: Request<Body>) -> (StatusCode, String, String) {
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let ctype = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, ctype, String::from_utf8(body.to_vec()).unwrap())
}

async fn get(app: Router, uri: &str) -> (StatusCode, String, String) {
    send(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

fn json_of(body: &str) -> Value {
    serde_json::from_str::<Value>(body).unwrap()["subsonic-response"].clone()
}

const AUTH: &str = "u=amin&p=sesame&v=1.16.1&c=test";

#[tokio::test]
async fn ping_json_has_opensubsonic_fields() {
    for path in ["/rest/ping", "/rest/ping.view"] {
        let (status, ctype, body) = get(app(true), &format!("{path}?{AUTH}&f=json")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(ctype.starts_with("application/json"));
        let r = json_of(&body);
        assert_eq!(r["status"], "ok");
        assert_eq!(r["version"], "1.16.1");
        assert_eq!(r["type"], "Lumen");
        assert_eq!(r["openSubsonic"], true);
        assert!(r["serverVersion"].is_string());
    }
}

#[tokio::test]
async fn xml_is_the_default() {
    let (_, ctype, body) = get(app(true), &format!("/rest/ping?{AUTH}")).await;
    assert!(ctype.starts_with("text/xml"));
    assert!(body.starts_with("<?xml"));
    assert!(body.contains("<subsonic-response "));
    assert!(body.contains("xmlns=\"http://subsonic.org/restapi\""));
    assert!(body.contains("status=\"ok\""));
    assert!(body.contains("openSubsonic=\"true\""));
    assert!(body.contains("type=\"Lumen\""));
}

#[tokio::test]
async fn jsonp_wraps_and_rejects_unsafe_callbacks() {
    let (_, ctype, body) = get(app(true), &format!("/rest/ping?{AUTH}&f=jsonp&callback=cb")).await;
    assert!(ctype.starts_with("text/javascript"));
    assert!(body.starts_with("cb({\"subsonic-response\":"));
    assert!(body.ends_with("})"));

    for bad in ["alert(1)//", "%3Cscript%3E", "a.b"] {
        let (_, ctype, body) = get(
            app(true),
            &format!("/rest/ping?{AUTH}&f=jsonp&callback={bad}"),
        )
        .await;
        assert!(ctype.starts_with("application/json"), "{bad}");
        assert!(!body.contains("alert(1)//("));
        assert_eq!(json_of(&body)["error"]["code"], 10);
    }
    let (_, _, body) = get(app(true), &format!("/rest/ping?{AUTH}&f=jsonp")).await;
    assert_eq!(json_of(&body)["error"]["code"], 10);
}

#[tokio::test]
async fn salted_token_auth_works() {
    let t = token("sesame", "c19b2d");
    let uri = format!("/rest/ping?u=amin&t={t}&s=c19b2d&v=1.16.1&c=x&f=json");
    assert_eq!(json_of(&get(app(true), &uri).await.2)["status"], "ok");

    let bad = format!("/rest/ping?u=amin&t={t}&s=zzz&v=1.16.1&c=x&f=json");
    let r = json_of(&get(app(true), &bad).await.2);
    assert_eq!(r["status"], "failed");
    assert_eq!(r["error"]["code"], 40);
}

#[tokio::test]
async fn enc_password_auth_works() {
    let uri = format!(
        "/rest/ping?u=amin&p=enc:{}&v=1&c=x&f=json",
        hex::encode("sesame")
    );
    assert_eq!(json_of(&get(app(true), &uri).await.2)["status"], "ok");
}

#[tokio::test]
async fn form_body_params_are_read() {
    let request = Request::post("/rest/ping")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("{AUTH}&f=json")))
        .unwrap();
    let (_, _, body) = send(app(true), request).await;
    assert_eq!(json_of(&body)["status"], "ok");
}

#[tokio::test]
async fn auth_errors_use_the_requested_format() {
    let (status, _, body) = get(app(true), "/rest/ping?u=amin&p=nope&v=1&c=x&f=json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_of(&body)["error"]["code"], 40);

    let (_, _, body) = get(app(true), "/rest/ping?f=json&v=1&c=x").await;
    assert_eq!(json_of(&body)["error"]["code"], 10);
    let (_, _, body) = get(app(true), "/rest/ping?u=amin&p=sesame&f=json").await;
    assert_eq!(json_of(&body)["error"]["code"], 10);

    let (_, _, body) = get(app(false), &format!("/rest/ping?{AUTH}&f=json")).await;
    assert_eq!(json_of(&body)["error"]["code"], 50);

    let (_, _, body) = get(app(true), "/rest/ping?u=amin&p=nope&v=1&c=x").await;
    assert!(body.contains("<error code=\"40\""));
}

#[tokio::test]
async fn error_bodies_never_echo_credentials() {
    let (_, _, body) = get(
        app(true),
        "/rest/ping?u=amin&p=hunter2secret&v=1&c=x&f=json",
    )
    .await;
    assert!(!body.contains("hunter2secret"));
}

#[tokio::test]
async fn get_license_is_valid() {
    for path in ["/rest/getLicense", "/rest/getLicense.view"] {
        let (_, _, body) = get(app(true), &format!("{path}?{AUTH}&f=json")).await;
        let r = json_of(&body);
        assert_eq!(r["status"], "ok");
        assert_eq!(r["license"]["valid"], true);
    }
    let (_, _, xml) = get(app(true), &format!("/rest/getLicense?{AUTH}")).await;
    assert!(xml.contains("<license "));
    assert!(xml.contains("valid=\"true\""));
}

#[tokio::test]
async fn extensions_list_needs_no_login() {
    for path in [
        "/rest/getOpenSubsonicExtensions",
        "/rest/getOpenSubsonicExtensions.view",
    ] {
        let (_, _, body) = get(app(true), &format!("{path}?f=json")).await;
        let r = json_of(&body);
        assert_eq!(r["status"], "ok");
        assert!(!r["openSubsonicExtensions"].as_array().unwrap().is_empty());
        assert_eq!(r["openSubsonicExtensions"][0]["name"], "formPost");
    }
    let (_, _, xml) = get(app(true), "/rest/getOpenSubsonicExtensions").await;
    assert!(xml.contains("<openSubsonicExtensions name=\"formPost\">"));
    assert!(xml.contains("<versions>1</versions>"));
}

#[tokio::test]
async fn unknown_endpoint_is_70_after_auth() {
    let (_, _, body) = get(app(true), &format!("/rest/getNothing?{AUTH}&f=json")).await;
    assert_eq!(json_of(&body)["error"]["code"], 70);
    let (_, _, body) = get(app(true), "/rest/getNothing?f=json&v=1&c=x").await;
    assert_eq!(json_of(&body)["error"]["code"], 10);
}

#[tokio::test]
async fn health_is_open_json() {
    let (status, ctype, body) = get(app(false), "/api/health").await;
    assert_eq!(status, StatusCode::OK);
    assert!(ctype.starts_with("application/json"));
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["status"], "ok");
    assert!(v["version"].is_string());
}

struct FakeArt;

impl lumen_server::cover::CoverArtSource for FakeArt {
    fn cover<'a>(&'a self, id: &'a str, size: Option<u32>) -> lumen_server::cover::CoverFuture<'a> {
        Box::pin(async move {
            match id {
                "hit" => Some(vec![0xFF, 0xD8, 0xFF, 0xE0, size.unwrap_or(0) as u8]),
                "text" => Some(b"<html>".to_vec()),
                _ => None,
            }
        })
    }
}

fn art_app() -> Router {
    let auth = SecretStoreAuth::new(Arc::new(MemoryStore::default()));
    auth.save(&Credential {
        username: "amin".into(),
        password: "sesame".into(),
    })
    .unwrap();
    lumen_server::app::router_with_art(Arc::new(auth), Some(Arc::new(FakeArt)))
}

async fn raw(app: Router, uri: &str) -> axum::response::Response {
    app.oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn cover_art_hit_has_safe_headers_on_both_paths() {
    for path in ["/rest/getCoverArt", "/rest/getCoverArt.view"] {
        let res = raw(art_app(), &format!("{path}?{AUTH}&id=hit&size=5000")).await;
        assert_eq!(res.status(), StatusCode::OK);
        let h = res.headers();
        assert_eq!(h[header::CONTENT_TYPE], "image/jpeg");
        assert_eq!(h[header::CACHE_CONTROL], "private, max-age=86400");
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let body = res.into_body().collect().await.unwrap().to_bytes();
        // 5000 is clamped to 1024, which the fake echoes as its low byte.
        assert_eq!(body[4], (1024u32 & 0xFF) as u8);
    }
}

#[tokio::test]
async fn cover_art_miss_is_error_70_without_paths() {
    let (_, _, body) = get(
        art_app(),
        &format!("/rest/getCoverArt?{AUTH}&id=nope&f=json"),
    )
    .await;
    let r = json_of(&body);
    assert_eq!(r["status"], "failed");
    assert_eq!(r["error"]["code"], 70);
    let (_, _, body) = get(
        art_app(),
        &format!("/rest/getCoverArt?{AUTH}&id=text&f=json"),
    )
    .await;
    assert_eq!(json_of(&body)["error"]["code"], 70);
    // No art source at all is also a miss.
    let (_, _, body) = get(
        app(true),
        &format!("/rest/getCoverArt?{AUTH}&id=hit&f=json"),
    )
    .await;
    assert_eq!(json_of(&body)["error"]["code"], 70);
}

#[tokio::test]
async fn cover_art_needs_id_and_login() {
    let (_, _, body) = get(art_app(), &format!("/rest/getCoverArt?{AUTH}&f=json")).await;
    assert_eq!(json_of(&body)["error"]["code"], 10);
    let (_, _, body) = get(
        art_app(),
        "/rest/getCoverArt?u=amin&p=wrong&v=1.16.1&c=t&id=hit&f=json",
    )
    .await;
    assert_eq!(json_of(&body)["error"]["code"], 40);
}

#[tokio::test]
async fn form_content_type_is_case_insensitive_with_parameters() {
    for ctype in [
        "application/x-www-form-urlencoded",
        "Application/X-WWW-Form-Urlencoded; charset=UTF-8",
    ] {
        let req = Request::post("/rest/ping")
            .header(header::CONTENT_TYPE, ctype)
            .body(Body::from("u=amin&p=sesame&v=1.16.1&c=t&f=json"))
            .unwrap();
        let (status, _, body) = send(app(true), req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&body)["status"], "ok", "{ctype}");
    }
}
