// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! HTTP server: REST API (with OpenAPI document and Swagger UI) and the web configuration page.
//!
//! - `GET  /`                  web UI
//! - `GET  /docs`              Swagger UI
//! - `GET  /api/openapi.json`  OpenAPI 3.1 document
//! - `/api/...`                REST API, see [`ApiDoc`]
//!
//! The server only does validation and image encoding/decoding; the video loop applies changes
//! (see [`crate::control`]).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use utoipa::{OpenApi, ToSchema};
use utoipa_swagger_ui::SwaggerUi;

use crate::control::{
    BackgroundImage, CameraStatus, Mode, ModelChoice, ModelStatus, OutputStatus, PatchError,
    Settings, SettingsPatch, Shared, Status,
};

/// Largest accepted background image upload.
const MAX_UPLOAD: usize = 25 * 1024 * 1024;
const INDEX_HTML: &str = include_str!("../web/index.html");

#[derive(OpenApi)]
#[openapi(
    info(
        title = "vcam API",
        description = "Configure the vcam virtual webcam at runtime: background mode, blur \
                       strength, background image and segmentation model. Changes apply to the \
                       next frame; camera, resolution and output device are fixed at startup and \
                       reported by `GET /api/status`.",
        license(name = "GPL-3.0-or-later", identifier = "GPL-3.0-or-later"),
    ),
    paths(
        get_status,
        get_config,
        patch_config,
        put_background,
        get_background,
        delete_background,
        get_preview
    ),
    components(schemas(
        Settings,
        SettingsPatch,
        Status,
        CameraStatus,
        OutputStatus,
        ModelStatus,
        Mode,
        ModelChoice,
        ApiError
    )),
    tags(
        (name = "config", description = "Runtime configuration"),
        (name = "status", description = "Instance information and live preview")
    )
)]
pub struct ApiDoc;

/// Error response body.
#[derive(Serialize, ToSchema)]
pub struct ApiError {
    /// Human-readable reason.
    #[schema(example = "blur_radius must be between 1 and 30")]
    pub error: String,
}

fn error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(ApiError { error: msg.into() })).into_response()
}

/// Builds the router (separate from [`serve`] so tests can drive it directly).
pub fn router(shared: Arc<Shared>) -> Router {
    let api = Router::new()
        .route("/status", get(get_status))
        .route("/config", get(get_config).patch(patch_config))
        .route(
            "/background",
            get(get_background)
                .put(put_background)
                .delete(delete_background)
                .layer(DefaultBodyLimit::max(MAX_UPLOAD)),
        )
        .route("/preview", get(get_preview));
    Router::new()
        .route("/", get(|| async { Html(INDEX_HTML) }))
        .nest("/api", api)
        .merge(SwaggerUi::new("/docs").url("/api/openapi.json", ApiDoc::openapi()))
        .with_state(shared)
}

/// Binds `addr` and serves on a background thread. Fails immediately if the address is taken.
pub fn serve(addr: SocketAddr, shared: Arc<Shared>) -> Result<()> {
    let listener = std::net::TcpListener::bind(addr)
        .with_context(|| format!("binding the HTTP server to {addr} (use --http or --no-http)"))?;
    listener.set_nonblocking(true)?;
    if !addr.ip().is_loopback() {
        log::warn!(
            "HTTP API on {addr} is reachable from the network and has no authentication: anyone \
             who can reach it can change your camera background"
        );
    }
    log::info!("web UI: http://{addr}/  (API docs: http://{addr}/docs)");
    std::thread::Builder::new()
        .name("http".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("http-worker")
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).expect("listener");
                if let Err(e) = axum::serve(listener, router(shared)).await {
                    log::error!("HTTP server stopped: {e}");
                }
            });
        })?;
    Ok(())
}

/// Instance information: camera, output, model, frame rate and timings.
#[utoipa::path(
    get,
    path = "/api/status",
    tag = "status",
    responses((status = 200, description = "Current status", body = Status))
)]
async fn get_status(State(shared): State<Arc<Shared>>) -> Json<Status> {
    Json(shared.status())
}

/// Current configuration.
#[utoipa::path(
    get,
    path = "/api/config",
    tag = "config",
    responses((status = 200, description = "Current configuration", body = Settings))
)]
async fn get_config(State(shared): State<Arc<Shared>>) -> Json<Settings> {
    Json(shared.settings())
}

/// Changes the configuration. Only the fields present are updated; changes apply to the next
/// frame. Switching the model loads it in the background (see `loading_model` in the status);
/// the previous model keeps running until the new one is ready.
#[utoipa::path(
    patch,
    path = "/api/config",
    tag = "config",
    request_body(
        content = SettingsPatch,
        example = json!({"mode": "blur", "blur_radius": 10})
    ),
    responses(
        (status = 200, description = "Updated configuration", body = Settings),
        (status = 400, description = "Invalid value or unknown field", body = ApiError),
        (status = 409, description = "Valid value that can't be used now (e.g. image mode \
                                      without a background image, unavailable model)",
         body = ApiError)
    )
)]
async fn patch_config(
    State(shared): State<Arc<Shared>>,
    body: Result<Json<SettingsPatch>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(patch) = match body {
        Ok(b) => b,
        Err(e) => return error(StatusCode::BAD_REQUEST, e.body_text()),
    };
    match shared.update_settings(&patch) {
        Ok(s) => Json(s).into_response(),
        Err(PatchError::Invalid(m)) => error(StatusCode::BAD_REQUEST, m),
        Err(PatchError::Conflict(m)) => error(StatusCode::CONFLICT, m),
    }
}

/// Sets the background image used by `mode: image`. The image is scaled and cropped to fill
/// the output frame. Does not change the mode by itself.
#[utoipa::path(
    put,
    path = "/api/background",
    tag = "config",
    request_body(
        description = "The image file (max 25 MB)",
        content(
            (Vec<u8> = "image/jpeg"),
            (Vec<u8> = "image/png"),
            (Vec<u8> = "image/webp")
        )
    ),
    responses(
        (status = 200, description = "Image stored; the updated configuration", body = Settings),
        (status = 400, description = "Not a decodable JPEG, PNG or WebP image", body = ApiError),
        (status = 413, description = "Image larger than 25 MB")
    )
)]
async fn put_background(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    if body.is_empty() {
        return error(
            StatusCode::BAD_REQUEST,
            "empty body: send the image file as the request body",
        );
    }
    // Decoding, resizing and saving the file are blocking work.
    let result = tokio::task::spawn_blocking(move || -> Result<Settings, String> {
        let bg = decode_background(&body, shared.width, shared.height)?;
        Ok(shared.set_background(Some((bg, &body))))
    })
    .await;
    match result {
        Ok(Ok(settings)) => Json(settings).into_response(),
        Ok(Err(m)) => error(StatusCode::BAD_REQUEST, m),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Decodes an image file into a background fitted to `w x h`, plus its UI thumbnail.
pub(crate) fn decode_background(bytes: &[u8], w: u32, h: u32) -> Result<BackgroundImage, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("not a decodable JPEG, PNG or WebP image: {e}"))?;
    Ok(BackgroundImage {
        rgb: crate::effects::fit_background(&img, w, h),
        thumbnail_jpeg: encode_jpeg(&img.thumbnail(320, 320).to_rgb8())?,
    })
}

/// Thumbnail of the current background image.
#[utoipa::path(
    get,
    path = "/api/background",
    tag = "config",
    responses(
        (status = 200, description = "JPEG thumbnail (max 320 px)", content_type = "image/jpeg",
         body = Vec<u8>),
        (status = 404, description = "No background image set", body = ApiError)
    )
)]
async fn get_background(State(shared): State<Arc<Shared>>) -> Response {
    match shared.background() {
        Some(bg) => jpeg_response(bg.thumbnail_jpeg.clone()),
        None => error(StatusCode::NOT_FOUND, "no background image set"),
    }
}

/// Removes the background image. If `mode` was `image`, it falls back to `blur`.
#[utoipa::path(
    delete,
    path = "/api/background",
    tag = "config",
    responses((status = 200, description = "The updated configuration", body = Settings))
)]
async fn delete_background(State(shared): State<Arc<Shared>>) -> Response {
    match tokio::task::spawn_blocking(move || shared.set_background(None)).await {
        Ok(settings) => Json(settings).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Snapshot of the virtual camera's current output, for live previews (poll it). Frames are
/// only captured for previews while this endpoint is being called, so the first call may wait
/// briefly.
#[utoipa::path(
    get,
    path = "/api/preview",
    tag = "status",
    responses(
        (status = 200, description = "Current output frame", content_type = "image/jpeg",
         body = Vec<u8>),
        (status = 503, description = "No frame available yet (retry)", body = ApiError)
    )
)]
async fn get_preview(State(shared): State<Arc<Shared>>) -> Response {
    shared.request_preview();
    let mut frame = shared.preview();
    for _ in 0..20 {
        if frame.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        frame = shared.preview();
    }
    let Some(yuyv) = frame else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "no frame yet, retry");
    };
    let (w, h) = (shared.width, shared.height);
    let jpeg = tokio::task::spawn_blocking(move || {
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        crate::capture::yuyv_to_rgb(&yuyv, w as usize * 2, w as usize, h as usize, &mut rgb);
        let img = image::RgbImage::from_raw(w, h, rgb).expect("frame size");
        encode_jpeg(&img)
    })
    .await;
    match jpeg {
        Ok(Ok(bytes)) => jpeg_response(bytes),
        Ok(Err(e)) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(crate) fn encode_jpeg(img: &image::RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(img)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn jpeg_response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    fn shared() -> Arc<Shared> {
        shared_with_store(None)
    }

    fn shared_with_store(store: Option<crate::persist::Store>) -> Arc<Shared> {
        Shared::new(
            Settings {
                mode: Mode::Blur,
                blur_radius: 6,
                smoothing: 0.5,
                model: Some(ModelChoice::Mediapipe),
                has_background_image: false,
            },
            None,
            Status {
                available_models: vec![ModelChoice::Mediapipe],
                ..Default::default()
            },
            8,
            4,
            store,
        )
    }

    async fn call(app: &Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, body.to_vec())
    }

    fn patch(json: &str) -> Request<Body> {
        Request::patch("/api/config")
            .header("content-type", "application/json")
            .body(Body::from(json.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn config_get_and_patch() {
        let app = router(shared());
        let (st, body) = call(
            &app,
            Request::get("/api/config").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            String::from_utf8(body)
                .unwrap()
                .contains("\"blur_radius\":6")
        );

        let (st, body) = call(&app, patch(r#"{"blur_radius": 12}"#)).await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            String::from_utf8(body)
                .unwrap()
                .contains("\"blur_radius\":12")
        );

        assert_eq!(
            call(&app, patch(r#"{"blur_radius": 99}"#)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            call(&app, patch(r#"{"bogus": 1}"#)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            call(&app, patch(r#"{"mode": "image"}"#)).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            call(&app, patch(r#"{"model": "rvm"}"#)).await.0,
            StatusCode::CONFLICT
        );
    }

    #[tokio::test]
    async fn background_upload_enables_image_mode() {
        let app = router(shared());
        let mut png = Vec::new();
        image::RgbImage::from_pixel(16, 16, image::Rgb([10, 200, 30]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let req = Request::put("/api/background")
            .header("content-type", "image/png")
            .body(Body::from(png))
            .unwrap();
        let (st, body) = call(&app, req).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        assert_eq!(
            call(&app, patch(r#"{"mode": "image"}"#)).await.0,
            StatusCode::OK
        );
        let (st, thumb) = call(
            &app,
            Request::get("/api/background").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(&thumb[..2], &[0xFF, 0xD8]); // JPEG

        let bad = Request::put("/api/background")
            .body(Body::from("nope"))
            .unwrap();
        assert_eq!(call(&app, bad).await.0, StatusCode::BAD_REQUEST);

        let del = Request::delete("/api/background")
            .body(Body::empty())
            .unwrap();
        let (st, body) = call(&app, del).await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            String::from_utf8(body)
                .unwrap()
                .contains("\"mode\":\"blur\"")
        );
    }

    #[tokio::test]
    async fn changes_are_saved() {
        let dir = crate::persist::testutil::TempDir::new("api");
        let store = || crate::persist::Store::new(dir.0.clone());
        let app = router(shared_with_store(Some(store())));
        assert_eq!(
            call(&app, patch(r#"{"blur_radius": 21}"#)).await.0,
            StatusCode::OK
        );
        assert_eq!(store().load().unwrap().blur_radius, Some(21));
        // Rejected changes are not saved.
        assert_eq!(
            call(&app, patch(r#"{"blur_radius": 0}"#)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(store().load().unwrap().blur_radius, Some(21));

        let mut png = Vec::new();
        image::RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let put = Request::put("/api/background")
            .body(Body::from(png.clone()))
            .unwrap();
        assert_eq!(call(&app, put).await.0, StatusCode::OK);
        assert_eq!(store().load_background().unwrap(), png); // the original file
        assert_eq!(
            call(&app, patch(r#"{"mode": "image"}"#)).await.0,
            StatusCode::OK
        );
        assert_eq!(store().load().unwrap().mode, Some(Mode::Image));

        let del = Request::delete("/api/background")
            .body(Body::empty())
            .unwrap();
        assert_eq!(call(&app, del).await.0, StatusCode::OK);
        assert!(store().load_background().is_none());
        assert_eq!(store().load().unwrap().mode, Some(Mode::Blur));

        let (_, body) = call(
            &app,
            Request::get("/api/status").body(Body::empty()).unwrap(),
        )
        .await;
        let st: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(
            st["settings_file"]
                .as_str()
                .unwrap()
                .ends_with("settings.json")
        );
    }

    #[tokio::test]
    async fn openapi_ui_and_preview() {
        let app = router(shared());
        let (st, body) = call(
            &app,
            Request::get("/api/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let doc: serde_json::Value = serde_json::from_slice(&body).unwrap();
        for p in [
            "/api/config",
            "/api/status",
            "/api/background",
            "/api/preview",
        ] {
            assert!(
                doc["paths"][p].is_object(),
                "{p} missing from OpenAPI document"
            );
        }
        let (st, body) = call(&app, Request::get("/").body(Body::empty()).unwrap()).await;
        assert_eq!(st, StatusCode::OK);
        assert!(String::from_utf8(body).unwrap().contains("<title>"));
        assert_eq!(
            call(&app, Request::get("/docs/").body(Body::empty()).unwrap())
                .await
                .0,
            StatusCode::OK
        );

        let sh = shared();
        sh.publish_preview(&[128u8; 8 * 4 * 2]);
        let (st, jpeg) = call(
            &router(sh),
            Request::get("/api/preview").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
    }
}
