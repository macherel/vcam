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
use serde::{Deserialize, Serialize};
use utoipa::{OpenApi, ToSchema};
use utoipa_swagger_ui::SwaggerUi;

use crate::background::{self, Background, BackgroundKind, VideoFile};
use crate::capture::{
    CameraDevice, CameraFormat, CameraSize, DeviceList, InputFormat, OutputDevice,
};
use crate::control::{
    CameraPatch, CameraSettings, CameraStatus, DecorationPatch, DraftBackground, Features,
    FeaturesPatch, Mode, ModelChoice, ModelStatus, OutputPatch, OutputSettings, OutputStatus,
    PatchError, Settings, SettingsPatch, Shared, Status, StickerPatch, StickersPatch,
};
use crate::decorations::{self, DecorationInfo, DecorationSettings, Place, Placement};
use crate::favorites::{Arrangement, Favorite, FavoriteFolder, FavoriteNode, Favorites};
use crate::live::{self, LiveBackground, LiveStatus};
use crate::overlay::{Sticker, StickerSettings};
use crate::stickers::{self, StickerImage, StickerLibrary};

/// Largest accepted background image upload.
const MAX_UPLOAD: usize = 300 * 1024 * 1024;
const INDEX_HTML: &str = include_str!("../web/index.html");
/// The page, with the system's language filled in: "Automatic" follows it, as the tray menu does.
fn index_html() -> String {
    let code = match crate::i18n::system() {
        Some(crate::i18n::Language::En) => "en",
        Some(crate::i18n::Language::Fr) => "fr",
        Some(crate::i18n::Language::De) => "de",
        _ => "",
    };
    INDEX_HTML.replacen(
        r#"<meta name="vcam-system-language" content="">"#,
        &format!(r#"<meta name="vcam-system-language" content="{code}">"#),
        1,
    )
}
/// The web UI's style sheets and scripts (see index.html), served at `/css/…` and `/js/…`.
const WEB_FILES: &[(&str, &str)] = &[
    (
        "css/background.css",
        include_str!("../web/css/background.css"),
    ),
    ("css/base.css", include_str!("../web/css/base.css")),
    ("css/dialogs.css", include_str!("../web/css/dialogs.css")),
    (
        "css/image-library.css",
        include_str!("../web/css/image-library.css"),
    ),
    ("css/language.css", include_str!("../web/css/language.css")),
    ("css/layout.css", include_str!("../web/css/layout.css")),
    ("css/preview.css", include_str!("../web/css/preview.css")),
    ("css/status.css", include_str!("../web/css/status.css")),
    ("css/stickers.css", include_str!("../web/css/stickers.css")),
    ("js/app.js", include_str!("../web/js/app.js")),
    ("js/background.js", include_str!("../web/js/background.js")),
    ("js/core.js", include_str!("../web/js/core.js")),
    (
        "js/decorations.js",
        include_str!("../web/js/decorations.js"),
    ),
    (
        "js/decoration-library.js",
        include_str!("../web/js/decoration-library.js"),
    ),
    ("js/devices.js", include_str!("../web/js/devices.js")),
    ("js/draft.js", include_str!("../web/js/draft.js")),
    ("js/favorites.js", include_str!("../web/js/favorites.js")),
    ("js/features.js", include_str!("../web/js/features.js")),
    ("js/i18n.js", include_str!("../web/js/i18n.js")),
    (
        "js/image-library.js",
        include_str!("../web/js/image-library.js"),
    ),
    ("js/language.js", include_str!("../web/js/language.js")),
    ("js/layout.js", include_str!("../web/js/layout.js")),
    ("js/locales/de.js", include_str!("../web/js/locales/de.js")),
    ("js/locales/fr.js", include_str!("../web/js/locales/fr.js")),
    ("js/preview.js", include_str!("../web/js/preview.js")),
    ("js/status.js", include_str!("../web/js/status.js")),
    (
        "js/sticker-boxes.js",
        include_str!("../web/js/sticker-boxes.js"),
    ),
    (
        "js/sticker-settings.js",
        include_str!("../web/js/sticker-settings.js"),
    ),
    ("js/stickers.js", include_str!("../web/js/stickers.js")),
];

#[derive(OpenApi)]
#[openapi(
    info(
        title = "vcam API",
        description = "Configure the vcam virtual webcam at runtime: background mode, blur \
                       strength, background image, segmentation model, camera and virtual camera \
                       output. Changes apply to the next frame and are saved for the next start. \
                       `GET /api/devices` lists the available cameras and outputs.",
        license(name = "GPL-3.0-or-later", identifier = "GPL-3.0-or-later"),
    ),
    paths(
        get_status,
        get_config,
        patch_config,
        put_background,
        put_background_url,
        locate_background,
        get_favorites,
        add_favorite,
        add_favorite_folder,
        rename_favorite,
        arrange_favorites,
        delete_favorite,
        get_background,
        delete_background,
        get_preview,
        get_devices,
        get_stickers,
        add_sticker_image,
        delete_sticker_image,
        get_decorations,
        add_decoration,
        delete_decoration,
        reset_features,
        get_draft,
        start_draft,
        patch_draft,
        discard_draft,
        apply_draft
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
        BackgroundKind,
        BackgroundUrl,
        LiveBackground,
        LiveStatus,
        Favorite,
        FavoriteFolder,
        FavoriteNode,
        Arrangement,
        NewFavorite,
        NewFavoriteFolder,
        FavoriteRename,
        CameraSettings,
        OutputSettings,
        CameraPatch,
        OutputPatch,
        StickerSettings,
        Sticker,
        StickersPatch,
        StickerPatch,
        DecorationSettings,
        DecorationPatch,
        DecorationInfo,
        Placement,
        Place,
        Features,
        FeaturesPatch,
        StickerImage,
        StickerLibrary,
        InputFormat,
        DeviceList,
        CameraDevice,
        CameraFormat,
        CameraSize,
        OutputDevice,
        ApiError
    )),
    tags(
        (name = "config", description = "Runtime configuration"),
        (name = "status", description = "Instance information and live preview"),
        (name = "draft", description = "Preparing changes: seen in the preview, not in the virtual \
                                        camera until applied")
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

/// A 409 if the feature `on` picks is switched off.
fn feature_off(shared: &Shared, on: impl Fn(&Features) -> bool, name: &str) -> Option<Response> {
    Features::check(on(&shared.settings().features), name)
        .err()
        .map(patch_error)
}

/// Builds the router (separate from [`serve`] so tests can drive it directly).
pub fn router(shared: Arc<Shared>) -> Router {
    // Built-in artwork, e.g. /stickers/kuro.svg and /decorations/crown.svg.
    let svg = |found: Option<&'static str>, what: &'static str| match found {
        Some(svg) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("image/svg+xml"),
                ),
                (
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("max-age=86400"),
                ),
            ],
            svg,
        )
            .into_response(),
        None => error(StatusCode::NOT_FOUND, format!("no such {what}")),
    };
    let sticker_svg = move |axum::extract::Path(file): axum::extract::Path<String>| async move {
        svg(
            file.strip_suffix(".svg").and_then(stickers::builtin_svg),
            "sticker image",
        )
    };
    let decoration_svg = move |axum::extract::Path(file): axum::extract::Path<String>| async move {
        svg(
            file.strip_suffix(".svg").and_then(decorations::builtin_svg),
            "decoration",
        )
    };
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
        .route("/background/url", axum::routing::put(put_background_url))
        .route("/background/locate", get(locate_background))
        .route(
            "/background/favorites",
            get(get_favorites).post(add_favorite),
        )
        .route(
            "/background/favorites/order",
            axum::routing::put(arrange_favorites),
        )
        .route(
            "/background/favorites/folders",
            axum::routing::post(add_favorite_folder),
        )
        .route(
            "/background/favorites/{id}",
            axum::routing::delete(delete_favorite).patch(rename_favorite),
        )
        .route("/preview", get(get_preview))
        .route("/devices", get(get_devices))
        .route(
            "/stickers",
            get(get_stickers)
                .post(add_sticker_image)
                .layer(DefaultBodyLimit::max(21 * 1024 * 1024)),
        )
        .route(
            "/stickers/{id}",
            axum::routing::delete(delete_sticker_image),
        )
        .route(
            "/decorations",
            get(get_decorations)
                .post(add_decoration)
                .layer(DefaultBodyLimit::max(21 * 1024 * 1024)),
        )
        .route(
            "/decorations/{id}",
            axum::routing::delete(delete_decoration),
        )
        .route("/features", axum::routing::delete(reset_features))
        .route(
            "/draft",
            get(get_draft)
                .post(start_draft)
                .patch(patch_draft)
                .delete(discard_draft),
        )
        .route("/draft/apply", axum::routing::post(apply_draft));
    Router::new()
        .route("/", get(|| async { Html(index_html()) }))
        .route("/css/{*path}", get(web_file))
        .route("/js/{*path}", get(web_file))
        .route("/stickers/{file}", get(sticker_svg))
        .route("/decorations/{file}", get(decoration_svg))
        .route("/stickers/custom/{file}", get(custom_sticker_image))
        .route("/decorations/custom/{file}", get(custom_decoration_image))
        .nest("/api", api)
        .merge(SwaggerUi::new("/docs").url("/api/openapi.json", ApiDoc::openapi()))
        .with_state(shared)
        .layer(axum::middleware::from_fn(check_host))
}

/// Refuses requests addressed to vcam by a domain name other than `localhost`. Without it, a web
/// page could point its own domain at 127.0.0.1 (DNS rebinding), then read the camera preview and
/// change the settings through the API, as if it were the web UI. IP addresses stay allowed, for
/// `--http` on another address; requests without a `Host` (not from a browser) too.
async fn check_host(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .map(|h| h.to_str().unwrap_or(""))
        .or_else(|| req.uri().authority().map(|a| a.as_str()));
    if let Some(host) = host
        && !host_allowed(host)
    {
        log::warn!("refused a request for host {host:?}: open vcam at http://127.0.0.1:<port>/");
        return error(
            StatusCode::FORBIDDEN,
            "vcam only answers requests for localhost or an IP address, such as 127.0.0.1",
        );
    }
    next.run(req).await
}

/// Whether a `Host` header names `localhost` or an IP address, with or without a port.
fn host_allowed(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        // [IPv6]:port
        match rest.split_once(']') {
            Some((ip, port)) if port.is_empty() || port.starts_with(':') => ip,
            _ => return false,
        }
    } else {
        match host.rsplit_once(':') {
            Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
            Some(_) => return false,
            None => host,
        }
    };
    name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::IpAddr>().is_ok()
}

/// One of the web UI's style sheets or scripts.
async fn web_file(uri: axum::http::Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let Some((_, text)) = WEB_FILES.iter().find(|(name, _)| *name == path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else {
        "text/javascript; charset=utf-8"
    };
    (
        [
            (header::CONTENT_TYPE, kind),
            // Always the running build's, never an older one the browser kept.
            (header::CACHE_CONTROL, "no-cache"),
        ],
        *text,
    )
        .into_response()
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

/// Face decorations: the built-in ones, then the image files in the user's folder
/// (`<config dir>/decorations`, see `decorations_folder` in `GET /api/status`: SVG, PNG, JPEG,
/// WebP or GIF), read again on every call. Use an `id` in `decoration.styles` in
/// `PATCH /api/config`.
#[utoipa::path(
    get,
    path = "/api/decorations",
    tag = "config",
    responses((status = 200, description = "Available decorations", body = Vec<DecorationInfo>))
)]
async fn get_decorations(State(shared): State<Arc<Shared>>) -> Response {
    let lib = shared.decorations.clone();
    match tokio::task::spawn_blocking(move || decorations::list(&lib)).await {
        Ok(list) => Json(list).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Adds a decoration (SVG, PNG, JPEG, WebP or GIF, at most 20 MB; a transparent background works
/// best) to the user's folder. The raw file is the request body. It goes on the head until
/// placed otherwise in `decoration.custom`. Answers with the new decoration; use its `id` in
/// `decoration.styles`.
#[utoipa::path(
    post,
    path = "/api/decorations",
    tag = "config",
    params(AddStickerQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, description = "Added", body = DecorationInfo),
        (status = 400, description = "Not a usable image", body = ApiError)
    )
)]
async fn add_decoration(
    State(shared): State<Arc<Shared>>,
    axum::extract::Query(q): axum::extract::Query<AddStickerQuery>,
    body: Bytes,
) -> Response {
    if let Some(off) = feature_off(&shared, |f| f.face_decorations, "face decorations") {
        return off;
    }
    let lib = shared.decorations.clone();
    let name = q.name.unwrap_or_default();
    match tokio::task::spawn_blocking(move || lib.add(&name, body.to_vec())).await {
        Ok(Ok(info)) => {
            log::info!("added decoration {:?}", info.id);
            (StatusCode::CREATED, Json(decorations::custom_info(info))).into_response()
        }
        Ok(Err(e)) => error(StatusCode::BAD_REQUEST, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Deletes a decoration from the user's folder, and from `decoration.styles`,
/// `decoration.disabled` and `decoration.custom`.
#[utoipa::path(
    delete,
    path = "/api/decorations/{id}",
    tag = "config",
    params(("id" = String, Path, description = "The decoration's id (its file name)")),
    responses(
        (status = 200, description = "Deleted; the updated configuration", body = Settings),
        (status = 400, description = "A built-in decoration", body = ApiError),
        (status = 404, description = "No such decoration", body = ApiError)
    )
)]
async fn delete_decoration(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    if let Some(off) = feature_off(&shared, |f| f.face_decorations, "face decorations") {
        return off;
    }
    if decorations::builtin_svg(&id).is_some() {
        return error(
            StatusCode::BAD_REQUEST,
            "built-in decorations can't be deleted: switch them off instead",
        );
    }
    let lib = shared.decorations.clone();
    let target = id.clone();
    match tokio::task::spawn_blocking(move || lib.remove(&target)).await {
        Ok(Ok(())) => log::info!("deleted decoration {id:?}"),
        Ok(Err(stickers::RemoveError::BuiltIn | stickers::RemoveError::NotFound)) => {
            return error(StatusCode::NOT_FOUND, "no such decoration");
        }
        Ok(Err(stickers::RemoveError::Io(e))) => return error(StatusCode::CONFLICT, e),
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
    let d = shared.settings().decoration;
    let without = |list: &[String]| {
        list.contains(&id)
            .then(|| list.iter().filter(|s| **s != id).cloned().collect())
    };
    let patch = DecorationPatch {
        styles: without(&d.styles),
        disabled: without(&d.disabled),
        custom: d
            .custom
            .contains_key(&id)
            .then(|| [(id.clone(), None)].into()),
        ..Default::default()
    };
    if patch.styles.is_some() || patch.disabled.is_some() || patch.custom.is_some() {
        let patch = SettingsPatch {
            decoration: Some(patch),
            ..Default::default()
        };
        if let Err(e) = shared.update_settings(&patch) {
            return patch_error(e);
        }
    }
    Json(shared.settings()).into_response()
}

/// Sticker images: the built-in ones (maneki-nekos, then objects), then the image files in the user's folder
/// (`<config dir>/stickers`: SVG, PNG, JPEG, WebP or GIF), read again on every call, with their
/// tags. Use an `id` as a sticker's `image` in `PATCH /api/config`.
#[utoipa::path(
    get,
    path = "/api/stickers",
    tag = "config",
    responses((status = 200, description = "Available images", body = StickerLibrary))
)]
async fn get_stickers(State(shared): State<Arc<Shared>>) -> Response {
    let lib = shared.stickers.clone();
    let st = shared.settings().stickers;
    let listed = move || {
        let mut list = lib.list(&st.tags);
        stickers::sort_by_order(&mut list.images, &st.order);
        list
    };
    match tokio::task::spawn_blocking(listed).await {
        Ok(list) => Json(list).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Query of `POST /api/stickers`.
#[derive(serde::Deserialize, utoipa::IntoParams)]
struct AddStickerQuery {
    /// The image's file name; the image is named after it (made unique, with the extension of
    /// the actual format).
    name: Option<String>,
}

/// Adds an image (SVG, PNG, JPEG, WebP or GIF, at most 20 MB) to the user's folder, at the end of
/// the images' order. The raw file is the request body. Answers with the new image; use its `id`
/// as a sticker's `image`.
#[utoipa::path(
    post,
    path = "/api/stickers",
    tag = "config",
    params(AddStickerQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, description = "Added", body = StickerImage),
        (status = 400, description = "Not a usable image", body = ApiError)
    )
)]
async fn add_sticker_image(
    State(shared): State<Arc<Shared>>,
    axum::extract::Query(q): axum::extract::Query<AddStickerQuery>,
    body: Bytes,
) -> Response {
    let lib = shared.stickers.clone();
    let name = q.name.unwrap_or_default();
    let added = move || {
        let info = lib.add(&name, body.to_vec())?;
        // The order of every image, the new one last (the user's images are otherwise sorted
        // by name, which could put it anywhere).
        let mut images = lib.list(&Default::default()).images;
        images.retain(|i| i.id != info.id);
        Ok::<_, String>((info, images))
    };
    match tokio::task::spawn_blocking(added).await {
        Ok(Ok((mut info, mut others))) => {
            log::info!("added sticker image {:?}", info.id);
            let st = shared.settings().stickers;
            stickers::sort_by_order(&mut others, &st.order);
            let mut order: Vec<String> = others.into_iter().map(|i| i.id).collect();
            order.push(info.id.clone());
            let patch = SettingsPatch {
                stickers: Some(StickersPatch {
                    order: Some(order),
                    ..Default::default()
                }),
                ..Default::default()
            };
            if let Err(e) = shared.update_settings(&patch) {
                log::warn!("couldn't put sticker image {:?} last: {e:?}", info.id);
            }
            info.tags = stickers::tags_of(&info.id, &st.tags);
            (StatusCode::CREATED, Json(info)).into_response()
        }
        Ok(Err(e)) => error(StatusCode::BAD_REQUEST, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Deletes an image from the user's folder, and from `stickers.disabled`, `stickers.tags` and
/// `stickers.order`.
/// The stickers showing it switch to another image: a random one with their tags for random
/// stickers, else the first image switched on.
#[utoipa::path(
    delete,
    path = "/api/stickers/{id}",
    tag = "config",
    params(("id" = String, Path, description = "The image's id (its file name)")),
    responses(
        (status = 200, description = "Deleted; the updated configuration", body = Settings),
        (status = 400, description = "A built-in image", body = ApiError),
        (status = 404, description = "No such image", body = ApiError)
    )
)]
async fn delete_sticker_image(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let lib = shared.stickers.clone();
    let target = id.clone();
    match tokio::task::spawn_blocking(move || lib.remove(&target)).await {
        Ok(Ok(())) => log::info!("deleted sticker image {id:?}"),
        Ok(Err(stickers::RemoveError::BuiltIn)) => {
            return error(StatusCode::BAD_REQUEST, "built-in images can't be deleted");
        }
        Ok(Err(stickers::RemoveError::NotFound)) => {
            return error(StatusCode::NOT_FOUND, "no such sticker image");
        }
        Ok(Err(stickers::RemoveError::Io(e))) => return error(StatusCode::CONFLICT, e),
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
    let st = shared.settings().stickers;
    let lib = shared.stickers.clone();
    let gone = id.clone();
    // Replacements for the stickers that showed it (listing reads the folder).
    let update = tokio::task::spawn_blocking(move || {
        let first = lib.first_enabled(&st.disabled, &st.order);
        let shown: Vec<String> = st.items.iter().map(|i| i.image.clone()).collect();
        st.items
            .iter()
            .filter(|i| i.image == gone)
            .map(|i| StickerPatch {
                id: i.id,
                image: Some(if i.random {
                    lib.random_image(&i.tags, &st.tags, &st.disabled, &gone, &shown)
                        .unwrap_or_default()
                } else {
                    first.clone()
                }),
                ..Default::default()
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let st = shared.settings().stickers;
    let disabled = st
        .disabled
        .contains(&id)
        .then(|| st.disabled.iter().filter(|d| **d != id).cloned().collect());
    let tags = st
        .tags
        .contains_key(&id)
        .then(|| [(id.clone(), Vec::new())].into());
    let order = st
        .order
        .contains(&id)
        .then(|| st.order.iter().filter(|o| **o != id).cloned().collect());
    if !update.is_empty() || disabled.is_some() || tags.is_some() || order.is_some() {
        let patch = SettingsPatch {
            stickers: Some(StickersPatch {
                update: (!update.is_empty()).then_some(update),
                disabled,
                tags,
                order,
                ..Default::default()
            }),
            ..Default::default()
        };
        if let Err(e) = shared.update_settings(&patch) {
            return patch_error(e);
        }
    }
    Json(shared.settings()).into_response()
}

/// A user's sticker image, as is. SVGs are sandboxed (no scripts, no external loads).
async fn custom_sticker_image(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(file): axum::extract::Path<String>,
) -> Response {
    custom_file(shared.stickers.clone(), file, "no such sticker image").await
}

/// A user's decoration, as is, sandboxed like the stickers.
async fn custom_decoration_image(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(file): axum::extract::Path<String>,
) -> Response {
    custom_file(shared.decorations.clone(), file, "no such decoration").await
}

/// An image file of the user's in `lib`'s folder, as is. SVGs are sandboxed (no scripts, no
/// external loads).
async fn custom_file(lib: stickers::Library, file: String, missing: &'static str) -> Response {
    let Some(path) = lib.custom_path(&file) else {
        return error(StatusCode::NOT_FOUND, missing);
    };
    match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(bytes)) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(stickers::content_type(&file)),
                ),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
                (
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                ),
                (
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static(
                        "default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox",
                    ),
                ),
            ],
            bytes,
        )
            .into_response(),
        _ => error(StatusCode::NOT_FOUND, missing),
    }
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
///
/// `camera` and `output` changes reopen the devices before the response is sent. Camera changes
/// are safe during a call (frames are scaled to the unchanged output size). Changing the output
/// size or device may be refused by v4l2loopback while an app is reading the virtual camera; on
/// any failure the previous devices are restored and the response is a 409.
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
                                      without a background image, unavailable model, a camera \
                                      or output that failed to open)",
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
    if let Err((status, m)) = check_names(&shared, &patch).await {
        return error(status, m);
    }
    match apply_live(&shared, &patch).await {
        Ok(s) => Json(s).into_response(),
        Err((status, m)) => error(status, m),
    }
}

/// Refuses a patch naming sticker images or decorations that don't exist.
async fn check_names(shared: &Arc<Shared>, patch: &SettingsPatch) -> Result<(), Failure> {
    if let Some(p) = &patch.stickers {
        let images = p
            .items
            .iter()
            .flatten()
            .map(|i| &i.image)
            .chain(p.update.iter().flatten().filter_map(|u| u.image.as_ref()));
        let lib = shared.stickers.clone();
        let images: Vec<String> = images.cloned().collect();
        let missing = tokio::task::spawn_blocking(move || {
            images.into_iter().find(|i| !i.is_empty() && !lib.exists(i))
        })
        .await
        .unwrap_or_default();
        if let Some(image) = missing {
            let folder = shared
                .stickers
                .dir()
                .map_or("the config directory's stickers folder".into(), |d| {
                    d.display().to_string()
                });
            return Err((
                StatusCode::CONFLICT,
                format!(
                    "no sticker image named {image:?} (built-in images, or image files in {folder})"
                ),
            ));
        }
    }
    if let Some(styles) = patch.decoration.as_ref().and_then(|d| d.styles.clone()) {
        let lib = shared.decorations.clone();
        let missing = tokio::task::spawn_blocking(move || {
            styles.into_iter().find(|s| !decorations::exists(&lib, s))
        })
        .await
        .unwrap_or_default();
        if let Some(id) = missing.filter(|id| decorations::valid_id(id)) {
            return Err((
                StatusCode::CONFLICT,
                format!("no decoration named {id:?} (see GET /api/decorations)"),
            ));
        }
    }
    Ok(())
}

/// Applies a patch to the live settings. Device changes are applied by the video loop first (with
/// rollback on failure); the rest of the patch is committed only if that worked.
async fn apply_live(shared: &Arc<Shared>, patch: &SettingsPatch) -> Result<Settings, Failure> {
    let _guard = shared.device_lock.lock().await;
    let current = shared.settings();
    let wanted = match current.patched(patch, &shared.available_models) {
        Ok(s) => s,
        Err(e) => return Err(patch_failure(e)),
    };
    if current.devices_differ(&wanted) {
        let sh = shared.clone();
        let (camera, output) = (wanted.camera.clone(), wanted.output.clone());
        match tokio::task::spawn_blocking(move || sh.request_devices(camera, output)).await {
            Ok(Ok(())) => {}
            Ok(Err(m)) => return Err((StatusCode::CONFLICT, m)),
            Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
        }
    }
    shared.update_settings(patch).map_err(patch_failure)
}

/// Switches every feature back to its default: all on but the face decorations. Their settings
/// are kept.
#[utoipa::path(
    delete,
    path = "/api/features",
    tag = "config",
    responses((status = 200, description = "Updated configuration", body = Settings))
)]
async fn reset_features(State(shared): State<Arc<Shared>>) -> Response {
    let patch = SettingsPatch {
        features: Some(Features::default().into()),
        ..Default::default()
    };
    match shared.update_settings(&patch) {
        Ok(s) => Json(s).into_response(),
        Err(e) => patch_error(e),
    }
}

/// Query of the background requests: which background they are about.
#[derive(Default, Deserialize, utoipa::IntoParams)]
struct DraftQuery {
    /// The draft's (see `POST /api/draft`) rather than the live one.
    #[serde(default)]
    draft: bool,
}

/// The changes being prepared: the settings as they will be once applied.
#[utoipa::path(
    get,
    path = "/api/draft",
    tag = "draft",
    responses(
        (status = 200, description = "The draft", body = Settings),
        (status = 404, description = "No changes are being prepared", body = ApiError)
    )
)]
async fn get_draft(State(shared): State<Arc<Shared>>) -> Response {
    match shared.draft() {
        Some(s) => Json(s).into_response(),
        None => error(StatusCode::NOT_FOUND, "no changes are being prepared"),
    }
}

/// Starts preparing changes (if not already): from now on `GET /api/preview` shows the draft,
/// while the virtual camera keeps showing the live settings. Change the draft with
/// `PATCH /api/draft` and the background requests with `?draft=true`, then apply it with
/// `POST /api/draft/apply` or throw it away with `DELETE /api/draft`. It is kept in memory only.
#[utoipa::path(
    post,
    path = "/api/draft",
    tag = "draft",
    responses((status = 200, description = "The draft", body = Settings))
)]
async fn start_draft(State(shared): State<Arc<Shared>>) -> Json<Settings> {
    Json(shared.start_draft())
}

/// Changes the draft, as `PATCH /api/config` changes the live settings. Only the background mode
/// and blur, the stickers placed (`stickers.enabled`, `items`, `update`) and the decorations worn
/// (`decoration.enabled`, `styles`) are prepared; the rest of the patch (devices, model,
/// features, language, the sticker and decoration libraries...) applies live at once.
#[utoipa::path(
    patch,
    path = "/api/draft",
    tag = "draft",
    request_body(
        content = SettingsPatch,
        example = json!({"mode": "image", "stickers": {"enabled": true}})
    ),
    responses(
        (status = 200, description = "The updated draft", body = Settings),
        (status = 400, description = "Invalid value or unknown field", body = ApiError),
        (status = 409, description = "No changes are being prepared, or a valid value that \
                                      can't be used now (as for `PATCH /api/config`)",
         body = ApiError)
    )
)]
async fn patch_draft(
    State(shared): State<Arc<Shared>>,
    body: Result<Json<SettingsPatch>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(patch) = match body {
        Ok(b) => b,
        Err(e) => return error(StatusCode::BAD_REQUEST, e.body_text()),
    };
    if let Err((status, m)) = check_names(&shared, &patch).await {
        return error(status, m);
    }
    let (draft, live) = patch.split_draft();
    // Check the draft's part before the live part changes anything.
    let Some(current) = shared.draft() else {
        return error(
            StatusCode::CONFLICT,
            "no changes are being prepared: start with POST /api/draft",
        );
    };
    if let Err(e) = current.patched(&draft, &shared.available_models) {
        return patch_error(e);
    }
    if let Err((status, m)) = apply_live(&shared, &live).await {
        return error(status, m);
    }
    match shared.update_draft(&draft) {
        Ok(s) => Json(s).into_response(),
        Err(e) => patch_error(e),
    }
}

/// Throws the draft away: the preview shows the live settings again.
#[utoipa::path(
    delete,
    path = "/api/draft",
    tag = "draft",
    responses((status = 200, description = "The live configuration", body = Settings))
)]
async fn discard_draft(State(shared): State<Arc<Shared>>) -> Json<Settings> {
    shared.discard_draft();
    Json(shared.settings())
}

/// Applies the draft: the virtual camera shows it from the next frame, and it is saved as the
/// live settings are. The draft is then gone.
#[utoipa::path(
    post,
    path = "/api/draft/apply",
    tag = "draft",
    responses(
        (status = 200, description = "The live configuration", body = Settings),
        (status = 409, description = "No changes are being prepared", body = ApiError)
    )
)]
async fn apply_draft(State(shared): State<Arc<Shared>>) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let bg = match shared.draft_background() {
            Some(b) => Some(ready_for_live(&shared, b)?),
            None => None,
        };
        shared.apply_draft(bg).map_err(patch_failure)
    })
    .await;
    match result {
        Ok(Ok(s)) => Json(s).into_response(),
        Ok(Err((status, m))) => error(status, m),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The draft's background, ready to be used live: a video moved into the config directory (so it
/// is also what gets restored at the next start).
fn ready_for_live(shared: &Shared, b: DraftBackground) -> Result<DraftBackground, Failure> {
    let internal = |m: String| (StatusCode::INTERNAL_SERVER_ERROR, m);
    if let Some(img) = &b.image
        && let background::Source::Video(file) = &img.source
        && file.temporary
        && let Some(store) = shared.store()
    {
        let path = store
            .install_background(&file.path)
            .map_err(|e| internal(format!("{e:#}")))?;
        let (w, h) = shared.frame_size();
        let fps = shared.settings().camera.fps;
        let file = Arc::new(VideoFile {
            path,
            temporary: false,
        });
        let bg = Background::from_video(file, w, h, fps).map_err(internal)?;
        return Ok(DraftBackground {
            image: Some(Arc::new(bg)),
            live: b.live,
        });
    }
    Ok(b)
}

/// A request's failure: its status and message.
type Failure = (StatusCode, String);

fn patch_failure(e: PatchError) -> Failure {
    match e {
        PatchError::Invalid(m) => (StatusCode::BAD_REQUEST, m),
        PatchError::Conflict(m) => (StatusCode::CONFLICT, m),
    }
}

fn patch_error(e: PatchError) -> Response {
    match e {
        PatchError::Invalid(m) => error(StatusCode::BAD_REQUEST, m),
        PatchError::Conflict(m) => error(StatusCode::CONFLICT, m),
    }
}

/// Cameras (with their formats, sizes and frame rates) and virtual camera outputs found on the
/// system, to choose `camera` and `output` values for `PATCH /api/config`.
#[utoipa::path(
    get,
    path = "/api/devices",
    tag = "status",
    responses((status = 200, description = "Video devices", body = DeviceList))
)]
async fn get_devices() -> Response {
    match tokio::task::spawn_blocking(crate::capture::list_devices).await {
        Ok(list) => Json(list).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Sets the background used by `mode: image`: a still image, an animated GIF/WebP/PNG, or a
/// video (MP4, WebM, MOV, MKV... played in a loop; needs ffmpeg, see `video_backgrounds` in the
/// status). It is scaled and cropped to fill the output frame. Does not change the mode by itself.
#[utoipa::path(
    put,
    path = "/api/background",
    tag = "config",
    params(DraftQuery),
    request_body(
        description = "The image, animation or video file (max 300 MB)",
        content(
            (Vec<u8> = "image/jpeg"),
            (Vec<u8> = "image/png"),
            (Vec<u8> = "image/gif"),
            (Vec<u8> = "image/webp"),
            (Vec<u8> = "video/mp4"),
            (Vec<u8> = "video/webm"),
            (Vec<u8> = "video/quicktime"),
            (Vec<u8> = "video/x-matroska")
        )
    ),
    responses(
        (status = 200, description = "Background stored; the updated configuration", body = Settings),
        (status = 400, description = "Not a decodable image, animation or video", body = ApiError),
        (status = 413, description = "File larger than 300 MB"),
        (status = 415, description = "A video, but ffmpeg is not installed", body = ApiError)
    )
)]
async fn put_background(
    State(shared): State<Arc<Shared>>,
    axum::extract::Query(q): axum::extract::Query<DraftQuery>,
    body: Bytes,
) -> Response {
    if let Some(off) = feature_off(&shared, |f| f.background_image, "background image") {
        return off;
    }
    if body.is_empty() {
        return error(
            StatusCode::BAD_REQUEST,
            "empty body: send the file as the request body",
        );
    }
    // Decoding, resizing and saving the file are blocking work.
    let result =
        tokio::task::spawn_blocking(move || set_background(&shared, &body, None, q.draft)).await;
    match result {
        Ok(Ok(settings)) => Json(settings).into_response(),
        Ok(Err((status, m))) => error(status, m),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Sets the background (the draft's, if `draft`) from a file's bytes. `live`: the link it is
/// refreshed from (images only).
fn set_background(
    shared: &Shared,
    body: &[u8],
    live: Option<(LiveBackground, LiveStatus)>,
    draft: bool,
) -> Result<Settings, (StatusCode, String)> {
    let to_draft = |bg, live| {
        shared
            .set_draft_background(Some(bg), live)
            .map_err(patch_failure)
    };
    if draft && shared.draft().is_none() {
        return Err((
            StatusCode::CONFLICT,
            "no changes are being prepared: start with POST /api/draft".into(),
        ));
    }
    let bad = |m: String| (StatusCode::BAD_REQUEST, m);
    let internal = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let (w, h) = shared.frame_size();
    if background::looks_like_image(body) {
        let bg = Background::from_image_bytes(Arc::new(body.to_vec()), w, h).map_err(bad)?;
        if draft {
            return to_draft(bg, live);
        }
        return Ok(shared.set_background(Some(bg), Some(body), live));
    }
    if live.is_some() {
        return Err(bad(
            "a refreshed link must point to a JPEG, PNG, GIF or WebP image".into(),
        ));
    }
    if !background::ffmpeg_available() {
        return Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not a JPEG, PNG, GIF or WebP image, and video backgrounds need ffmpeg, which is not \
             installed"
                .into(),
        ));
    }
    // A video: write it to a private file, check that ffmpeg can read it, then move it into place
    // (into the config directory, so it is also what gets restored at the next start).
    let fps = shared.settings().camera.fps;
    let upload = match shared.store() {
        Some(store) => store
            .upload_path()
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?,
        None => std::env::temp_dir().join(format!(
            "vcam-{}-{}.background",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        )),
    };
    background::write_private(&upload, body).map_err(internal)?;
    let uploaded = Arc::new(VideoFile {
        path: upload.clone(),
        temporary: true, // deleted if anything below fails
    });
    let probe = Background::from_video(uploaded.clone(), w, h, fps).map_err(bad)?;
    if draft {
        // Moved into place once applied.
        return to_draft(probe, None);
    }
    drop(probe);
    let file = match shared.store() {
        Some(store) => {
            let path = store
                .install_background(&upload)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
            Arc::new(VideoFile {
                path,
                temporary: false,
            })
        }
        None => uploaded, // stays a temporary file for this run
    };
    let bg = Background::from_video(file, w, h, fps).map_err(bad)?;
    Ok(shared.set_background(Some(bg), None, None))
}

/// Where to download a background from.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackgroundUrl {
    /// A link to an image, animation or video file: `http://`, `https://` or `file://`, or the
    /// path of a file on the computer running vcam (absolute, or starting with `~`). It may
    /// contain the current local date and time: `{YYYY}`, `{YY}`, `{MM}`, `{DD}`, `{hh}`, `{mm}`.
    #[schema(example = "https://example.com/webcam/{YYYY}/{MM}/{DD}/{hh}-{mm}.jpg")]
    url: String,
    /// Download a new image every this many minutes (1-1440; images only). `{mm}` is then
    /// rounded down to a multiple of it, counted from midnight, and when the newest image isn't
    /// published yet (HTTP 403 or 404, or no such file), the previous ones are used. Leave it out
    /// to download once.
    #[schema(minimum = 1, maximum = 1440, example = 10)]
    refresh_minutes: Option<u32>,
}

/// Sets the background from a link: vcam downloads or reads the file (max 300 MB, 2 minutes for a
/// download) and uses it
/// as with `PUT /api/background`, once or every `refresh_minutes`. Does not change the mode by
/// itself.
#[utoipa::path(
    put,
    path = "/api/background/url",
    tag = "config",
    params(DraftQuery),
    request_body = BackgroundUrl,
    responses(
        (status = 200, description = "Background stored; the updated configuration", body = Settings),
        (status = 400, description = "Not a supported link, an unknown placeholder, or not a decodable image, animation or video", body = ApiError),
        (status = 404, description = "No such local file", body = ApiError),
        (status = 413, description = "File larger than 300 MB", body = ApiError),
        (status = 415, description = "A video, but ffmpeg is not installed", body = ApiError),
        (status = 502, description = "The download or reading failed", body = ApiError)
    )
)]
async fn put_background_url(
    State(shared): State<Arc<Shared>>,
    axum::extract::Query(q): axum::extract::Query<DraftQuery>,
    Json(req): Json<BackgroundUrl>,
) -> Response {
    if let Some(off) = feature_off(&shared, Features::links, "background links") {
        return off;
    }
    let result = tokio::task::spawn_blocking(move || {
        background_from_url(&shared, req, live::now(), q.draft)
    })
    .await;
    match result {
        Ok(Ok(settings)) => Json(settings).into_response(),
        Ok(Err((status, m))) => error(status, m),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn background_from_url(
    shared: &Shared,
    req: BackgroundUrl,
    now: i64,
    draft: bool,
) -> Result<Settings, (StatusCode, String)> {
    let live = LiveBackground {
        url: req.url.trim().to_string(),
        refresh_minutes: req.refresh_minutes.unwrap_or(1),
    };
    live.validate().map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let fetched = live::fetch_newest(&live, now, None, live::LocalTime::at, live::download)
        .map_err(|e| {
            let status = match e {
                live::DownloadError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
                live::DownloadError::NoFile(_) => StatusCode::NOT_FOUND,
                _ => StatusCode::BAD_GATEWAY,
            };
            let hint = if live::is_template(&live.url) && req.refresh_minutes.is_some() {
                " (for this slot and the previous ones)"
            } else {
                ""
            };
            (status, format!("{e}{hint}"))
        })?;
    let refreshed = req.refresh_minutes.map(|_| {
        let status = LiveStatus {
            url: Some(fetched.url.clone()),
            slot: Some(fetched.slot),
            error: None,
        };
        (live, status)
    });
    set_background(shared, &fetched.bytes, refreshed, draft)
}

/// Query of `GET /api/background/locate`.
#[derive(serde::Deserialize, utoipa::IntoParams)]
struct LocateQuery {
    /// The file's name, without its folder.
    name: String,
    /// Its size, in bytes.
    size: u64,
}

/// Where a file is on this computer.
#[derive(Serialize, ToSchema)]
pub struct Located {
    /// Its full path, usable as a link in `PUT /api/background/url` and the favorites.
    #[schema(example = "/home/me/Pictures/beach.jpg")]
    path: String,
}

/// Finds where a file chosen or dropped in the web page is on this computer (browsers don't
/// tell): a file with this name and size (and the same bytes as the current background, when it
/// has this size, i.e. was just uploaded), in the user's
/// pictures, videos, downloads, desktop and documents folders, then the rest of the home folder
/// (hidden folders skipped; at most 3 seconds of search).
#[utoipa::path(
    get,
    path = "/api/background/locate",
    tag = "config",
    params(LocateQuery),
    responses(
        (status = 200, description = "Found", body = Located),
        (status = 404, description = "Not found", body = ApiError)
    )
)]
async fn locate_background(
    State(shared): State<Arc<Shared>>,
    axum::extract::Query(q): axum::extract::Query<LocateQuery>,
) -> Response {
    if let Some(off) = feature_off(&shared, Features::links, "background links") {
        return off;
    }
    let found = tokio::task::spawn_blocking(move || {
        // Just uploaded: the current background has its bytes, so the file found must too.
        let uploaded = shared
            .store()
            .map(|s| s.background_path())
            .filter(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() == q.size));
        crate::locate::find(&q.name, q.size, uploaded.as_deref())
    })
    .await;
    match found {
        Ok(Some(path)) => Json(Located {
            path: path.to_string_lossy().into_owned(),
        })
        .into_response(),
        Ok(None) => error(
            StatusCode::NOT_FOUND,
            "this file wasn't found in your folders",
        ),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Answers with the favorites, or the error of a change to them.
fn favorites_result(result: Result<Favorites, String>) -> Response {
    match result {
        Ok(favs) => Json(favs.0).into_response(),
        Err(e) if e.starts_with("no such") => error(StatusCode::NOT_FOUND, e),
        Err(e) if e.contains("reload them") => error(StatusCode::CONFLICT, e),
        Err(e) => error(StatusCode::BAD_REQUEST, e),
    }
}

/// The favorite background links, in folders: a list of links and folders, in order, a folder
/// having its own list in `items`.
#[utoipa::path(
    get,
    path = "/api/background/favorites",
    tag = "config",
    responses((status = 200, description = "The favorites", body = Vec<FavoriteNode>))
)]
async fn get_favorites(State(shared): State<Arc<Shared>>) -> Response {
    Json(shared.favorites().0).into_response()
}

/// A link to keep as a favorite.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewFavorite {
    /// Up to 80 characters; by default, a name taken from the link.
    #[schema(example = "Grenoble Bastille")]
    name: Option<String>,
    /// As in `PUT /api/background/url`.
    #[schema(example = "https://example.com/webcam/{YYYY}/{MM}/{DD}/{hh}-{mm}.jpg")]
    url: String,
    /// As in `PUT /api/background/url`.
    #[schema(minimum = 1, maximum = 1440, example = 10)]
    refresh_minutes: Option<u32>,
    /// The id of the folder to put it in (at the end); by default, the top level.
    folder: Option<u32>,
}

/// Keeps a link as a favorite (use it with `PUT /api/background/url`). Adding the same link
/// and interval again renames it, where it is.
#[utoipa::path(
    post,
    path = "/api/background/favorites",
    tag = "config",
    request_body = NewFavorite,
    responses(
        (status = 200, description = "The updated favorites", body = Vec<FavoriteNode>),
        (status = 400, description = "Invalid link or interval, or too many favorites", body = ApiError),
        (status = 404, description = "No such folder", body = ApiError)
    )
)]
async fn add_favorite(State(shared): State<Arc<Shared>>, Json(req): Json<NewFavorite>) -> Response {
    if let Some(off) = feature_off(&shared, Features::links, "background links") {
        return off;
    }
    let name = req.name.unwrap_or_default();
    // Checking a local link reads nothing, but a slow home folder lookup (`~`) may block.
    match tokio::task::spawn_blocking(move || {
        shared.change_favorites(|f| f.add_link(&name, &req.url, req.refresh_minutes, req.folder))
    })
    .await
    {
        Ok(result) => favorites_result(result),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// A folder of favorites to create.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewFavoriteFolder {
    /// Up to 80 characters.
    #[schema(example = "Webcams")]
    name: String,
    /// The id of the folder to put it in (at the end); by default, the top level.
    parent: Option<u32>,
}

/// Creates an empty folder of favorites, at most 32 levels deep.
#[utoipa::path(
    post,
    path = "/api/background/favorites/folders",
    tag = "config",
    request_body = NewFavoriteFolder,
    responses(
        (status = 200, description = "The updated favorites", body = Vec<FavoriteNode>),
        (status = 400, description = "No name, too many folders or too deep", body = ApiError),
        (status = 404, description = "No such parent folder", body = ApiError)
    )
)]
async fn add_favorite_folder(
    State(shared): State<Arc<Shared>>,
    Json(req): Json<NewFavoriteFolder>,
) -> Response {
    if let Some(off) = feature_off(&shared, Features::links, "background links") {
        return off;
    }
    favorites_result(shared.change_favorites(|f| f.add_folder(&req.name, req.parent)))
}

/// A new name for a favorite or a folder.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FavoriteRename {
    /// Up to 80 characters.
    #[schema(example = "Grenoble")]
    name: String,
}

/// Renames a favorite or a folder.
#[utoipa::path(
    patch,
    path = "/api/background/favorites/{id}",
    tag = "config",
    params(("id" = u32, Path, description = "The favorite's or folder's id")),
    request_body = FavoriteRename,
    responses(
        (status = 200, description = "The updated favorites", body = Vec<FavoriteNode>),
        (status = 400, description = "Empty name", body = ApiError),
        (status = 404, description = "No such favorite or folder", body = ApiError)
    )
)]
async fn rename_favorite(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(id): axum::extract::Path<u32>,
    Json(req): Json<FavoriteRename>,
) -> Response {
    favorites_result(shared.change_favorites(|f| f.rename(id, &req.name)))
}

/// Moves favorites and folders: send where each of them goes, as a list in order, folders with
/// their own list in `items` (the same shape as `GET /api/background/favorites`, with only the
/// ids).
#[utoipa::path(
    put,
    path = "/api/background/favorites/order",
    tag = "config",
    request_body(content = Vec<Arrangement>,
        example = json!([{"id": 4, "items": [{"id": 3}, {"id": 1}]}, {"id": 2}])),
    responses(
        (status = 200, description = "The rearranged favorites", body = Vec<FavoriteNode>),
        (status = 400, description = "Folders too deep", body = ApiError),
        (status = 409, description = "Not each favorite and folder once (they changed meanwhile)", body = ApiError)
    )
)]
async fn arrange_favorites(
    State(shared): State<Arc<Shared>>,
    Json(layout): Json<Vec<Arrangement>>,
) -> Response {
    favorites_result(shared.arrange_favorites(&layout))
}

/// Removes a favorite, or a folder with all it contains (the background itself is not changed).
#[utoipa::path(
    delete,
    path = "/api/background/favorites/{id}",
    tag = "config",
    params(("id" = u32, Path, description = "The favorite's or folder's id")),
    responses(
        (status = 200, description = "The updated favorites", body = Vec<FavoriteNode>),
        (status = 404, description = "No such favorite or folder", body = ApiError)
    )
)]
async fn delete_favorite(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(id): axum::extract::Path<u32>,
) -> Response {
    favorites_result(shared.change_favorites(|f| {
        if f.remove(id) {
            Ok(())
        } else {
            Err("no such favorite or folder".to_string())
        }
    }))
}

/// Thumbnail of the current background (first frame for animations and videos).
#[utoipa::path(
    get,
    path = "/api/background",
    tag = "config",
    params(DraftQuery),
    responses(
        (status = 200, description = "JPEG thumbnail (max 320 px)", content_type = "image/jpeg",
         body = Vec<u8>),
        (status = 404, description = "No background image set", body = ApiError)
    )
)]
async fn get_background(
    State(shared): State<Arc<Shared>>,
    axum::extract::Query(q): axum::extract::Query<DraftQuery>,
) -> Response {
    let bg = match shared.draft_background().filter(|_| q.draft) {
        Some(own) => own.image,
        None => shared.background(),
    };
    match bg {
        Some(bg) => jpeg_response(bg.thumbnail_jpeg.clone()),
        None => error(StatusCode::NOT_FOUND, "no background image set"),
    }
}

/// Removes the background. If `mode` was `image`, it falls back to `blur`.
#[utoipa::path(
    delete,
    path = "/api/background",
    tag = "config",
    params(DraftQuery),
    responses(
        (status = 200, description = "The updated configuration (the draft's, with `draft`)",
         body = Settings),
        (status = 409, description = "`draft`, but no changes are being prepared",
         body = ApiError)
    )
)]
async fn delete_background(
    State(shared): State<Arc<Shared>>,
    axum::extract::Query(q): axum::extract::Query<DraftQuery>,
) -> Response {
    if q.draft {
        return match shared.set_draft_background(None, None) {
            Ok(s) => Json(s).into_response(),
            Err(e) => patch_error(e),
        };
    }
    match tokio::task::spawn_blocking(move || shared.set_background(None, None, None)).await {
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
    let Some(p) = frame else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "no frame yet, retry");
    };
    let jpeg = tokio::task::spawn_blocking(move || {
        let (w, h) = (p.width, p.height);
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        crate::capture::yuyv_to_rgb(&p.yuyv, w as usize * 2, w as usize, h as usize, &mut rgb);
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
        shared_with(store, crate::stickers::Library::new(None))
    }

    fn shared_with(
        store: Option<crate::persist::Store>,
        library: crate::stickers::Library,
    ) -> Arc<Shared> {
        let mut settings = Settings {
            model: Some(ModelChoice::Mediapipe),
            ..crate::control::tests::base()
        };
        (settings.output.width, settings.output.height) = (8, 4);
        let (shared, device_rx) = Shared::new(
            settings,
            None,
            Status {
                available_models: vec![ModelChoice::Mediapipe],
                ..Default::default()
            },
            store,
            library.clone(),
            // Beside the stickers' folder, as in the config directory.
            crate::stickers::Library::new(
                library
                    .dir()
                    .and_then(|d| d.parent())
                    .map(|d| d.join(decorations::FOLDER)),
            ),
        );
        // Stand-in for the video loop: accepts device changes, except opening /dev/zero.
        std::thread::spawn(move || {
            for req in device_rx {
                let res = if req.camera.device == "/dev/zero" {
                    Err("cannot open /dev/zero as a camera".to_string())
                } else {
                    Ok(())
                };
                let _ = req.reply.send(res);
            }
        });
        shared
    }

    async fn call(app: &Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, body.to_vec())
    }

    #[test]
    fn hosts_allowed() {
        for ok in [
            "127.0.0.1:8137",
            "127.0.0.1",
            "localhost:8137",
            "LOCALHOST",
            "[::1]:8137",
            "[::1]",
            "192.168.1.20:8137",
        ] {
            assert!(host_allowed(ok), "{ok}");
        }
        for bad in [
            "evil.example:8137",
            "evil.example",
            "localhost.evil.example:8137",
            "127.0.0.1.nip.io:8137",
            "127.0.0.1:80x",
            "[::1",
            "[::1]x",
            "",
        ] {
            assert!(!host_allowed(bad), "{bad}");
        }
    }

    /// A page served from another domain that resolves to 127.0.0.1 (DNS rebinding) gets nothing.
    #[tokio::test]
    async fn other_hosts_are_refused() {
        let app = router(shared());
        let get = |path: &str, host: Option<&str>| {
            let mut req = Request::get(path);
            if let Some(h) = host {
                req = req.header("host", h);
            }
            req.body(Body::empty()).unwrap()
        };
        for path in ["/", "/api/config", "/api/preview", "/docs/"] {
            let (st, _) = call(&app, get(path, Some("evil.example:8137"))).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{path}");
        }
        let mut change = patch(r#"{"blur_radius": 3}"#);
        change
            .headers_mut()
            .insert("host", HeaderValue::from_static("evil.example:8137"));
        assert_eq!(call(&app, change).await.0, StatusCode::FORBIDDEN);
        for host in [Some("127.0.0.1:8137"), Some("localhost:8137"), None] {
            assert_eq!(call(&app, get("/api/config", host)).await.0, StatusCode::OK);
        }
    }

    fn patch(json: &str) -> Request<Body> {
        Request::patch("/api/config")
            .header("content-type", "application/json")
            .body(Body::from(json.to_string()))
            .unwrap()
    }

    /// The page tells its script the system's language, for "Automatic".
    #[test]
    fn the_page_carries_the_system_language() {
        let page = index_html();
        let code = match crate::i18n::system() {
            Some(crate::i18n::Language::Fr) => "fr",
            Some(crate::i18n::Language::De) => "de",
            Some(crate::i18n::Language::En) => "en",
            _ => "",
        };
        assert!(page.contains(&format!(
            r#"<meta name="vcam-system-language" content="{code}">"#
        )));
    }

    /// Every file of web/css and web/js is served, and the page loads them all: index.html, then the
    /// modules' imports.
    #[tokio::test]
    async fn the_page_files_are_all_served() {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    let web = concat!(env!("CARGO_MANIFEST_DIR"), "/web/");
                    out.push(
                        path.to_str()
                            .unwrap()
                            .strip_prefix(web)
                            .unwrap()
                            .to_string(),
                    );
                }
            }
        }
        let mut on_disk = Vec::new();
        for dir in ["css", "js"] {
            walk(
                &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("web")
                    .join(dir),
                &mut on_disk,
            );
        }
        on_disk.sort();
        let mut table: Vec<String> = WEB_FILES.iter().map(|(name, _)| name.to_string()).collect();
        table.sort();
        assert_eq!(table, on_disk, "WEB_FILES must list web/css and web/js");

        // What index.html loads, then what those modules import, relative to each module.
        let mut todo: Vec<String> = INDEX_HTML
            .split(['"', '\''])
            .filter_map(|part| part.strip_prefix('/'))
            .filter(|p| p.starts_with("css/") || p.starts_with("js/"))
            .map(str::to_string)
            .collect();
        let mut loaded = std::collections::BTreeSet::new();
        let app = router(shared());
        while let Some(path) = todo.pop() {
            if !loaded.insert(path.clone()) {
                continue;
            }
            let res = app
                .clone()
                .oneshot(
                    Request::get(format!("/{path}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "{path}");
            let kind = res.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .to_string();
            let js = path.ends_with(".js");
            assert!(
                kind.starts_with(if js { "text/javascript" } else { "text/css" }),
                "{path}: {kind}"
            );
            if !js {
                continue;
            }
            let dir = &path[..path.rfind('/').unwrap()];
            let text = WEB_FILES.iter().find(|(name, _)| *name == path).unwrap().1;
            for line in text.lines().filter(|l| l.starts_with("import ")) {
                let target = line.split('"').nth(1).expect(line);
                let mut parts: Vec<&str> = dir.split('/').collect();
                for part in target.split('/') {
                    match part {
                        "." => {}
                        ".." => {
                            parts.pop();
                        }
                        _ => parts.push(part),
                    }
                }
                todo.push(parts.join("/"));
            }
        }
        assert_eq!(
            loaded.into_iter().collect::<Vec<_>>(),
            table,
            "the page loads every file"
        );
        let (st, _) = call(
            &app,
            Request::get("/js/nope.js").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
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
    async fn drafts_are_applied_or_thrown_away() {
        let shared = shared();
        let app = router(shared.clone());
        let json = |b: Vec<u8>| serde_json::from_slice::<serde_json::Value>(&b).unwrap();
        let req = |method: &str, uri: &str, body: &str| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        // Nothing to change or apply before starting.
        assert_eq!(
            call(&app, req("GET", "/api/draft", "")).await.0,
            StatusCode::NOT_FOUND
        );
        let (st, _) = call(
            &app,
            req("PATCH", "/api/draft", r#"{"mode": "passthrough"}"#),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            call(&app, req("POST", "/api/draft/apply", "")).await.0,
            StatusCode::CONFLICT
        );

        let (st, _) = call(&app, req("POST", "/api/draft", "")).await;
        assert_eq!(st, StatusCode::OK);
        // What a draft prepares stays in it; the rest applies at once, and shows in it too.
        let changes = r#"{"mode": "passthrough", "blur_radius": 20, "language": "de",
            "stickers": {"enabled": true, "items": [{"id": 1, "image": "classic", "x": 0.2,
            "y": 0.3, "size": 0.2, "wave": true, "angle": 10}], "order": ["robot"]},
            "decoration": {"enabled": true, "styles": ["blush"], "disabled": ["clown-nose"]}}"#;
        let (st, body) = call(&app, req("PATCH", "/api/draft", changes)).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let draft = json(body);
        assert_eq!(draft["mode"], "passthrough");
        assert_eq!(draft["blur_radius"], 20);
        assert_eq!(draft["stickers"]["items"][0]["angle"], 10.0);
        assert_eq!(draft["language"], "de");
        let live = shared.settings();
        assert_eq!(live.mode, Mode::Blur);
        assert_ne!(live.blur_radius, 20);
        assert_eq!(live.stickers.items[0].angle, 0.0); // the default sticker
        assert!(live.decoration.styles.is_empty());
        assert_eq!(live.language, crate::i18n::Language::De);
        assert_eq!(live.stickers.order, ["robot"]);
        assert_eq!(live.decoration.disabled, ["clown-nose"]);
        // Live changes made meanwhile show in the draft, but for what it prepares.
        call(&app, patch(r#"{"language": "fr", "blur_radius": 3}"#)).await;
        let (_, body) = call(&app, req("GET", "/api/draft", "")).await;
        let draft = json(body);
        assert_eq!(draft["language"], "fr");
        assert_eq!(draft["blur_radius"], 20);
        // A draft's invalid change changes nothing, live included.
        let bad = r#"{"mode": "image", "language": "en"}"#;
        assert_eq!(
            call(&app, req("PATCH", "/api/draft", bad)).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(shared.settings().language, crate::i18n::Language::Fr);

        // The draft's own background, seen only through `?draft=true` until applied.
        let mut png = Vec::new();
        image::RgbImage::from_pixel(16, 16, image::Rgb([10, 200, 30]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let put = Request::put("/api/background?draft=true")
            .body(Body::from(png))
            .unwrap();
        let (st, body) = call(&app, put).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        assert_eq!(json(body)["has_background_image"], true);
        assert!(!shared.settings().has_background_image);
        let thumb = |q: &str| {
            Request::get(format!("/api/background{q}"))
                .body(Body::empty())
                .unwrap()
        };
        assert_eq!(call(&app, thumb("")).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, thumb("?draft=true")).await.0, StatusCode::OK);
        let (st, _) = call(&app, req("PATCH", "/api/draft", r#"{"mode": "image"}"#)).await;
        assert_eq!(st, StatusCode::OK);

        let (st, body) = call(&app, req("POST", "/api/draft/apply", "")).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let live = shared.settings();
        assert_eq!(live.mode, Mode::Image);
        assert!(live.has_background_image && shared.background().is_some());
        assert_eq!(live.blur_radius, 20);
        assert_eq!(live.stickers.items[0].angle, 10.0);
        assert_eq!(live.decoration.styles, ["blush"]);
        assert_eq!(live.language, crate::i18n::Language::Fr);
        assert_eq!(
            call(&app, req("GET", "/api/draft", "")).await.0,
            StatusCode::NOT_FOUND
        );

        // Thrown away: nothing changes live.
        call(&app, req("POST", "/api/draft", "")).await;
        let del = Request::delete("/api/background?draft=true")
            .body(Body::empty())
            .unwrap();
        let (_, body) = call(&app, del).await;
        assert_eq!(json(body)["mode"], "blur");
        call(
            &app,
            req("PATCH", "/api/draft", r#"{"stickers": {"items": []}}"#),
        )
        .await;
        let (st, body) = call(&app, req("DELETE", "/api/draft", "")).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(json(body)["mode"], "image");
        assert!(shared.background().is_some());
        assert_eq!(shared.settings().stickers.items[0].angle, 10.0);
    }

    #[tokio::test]
    async fn background_from_a_url() {
        let mut png = Vec::new();
        image::RgbImage::from_pixel(16, 16, image::Rgb([10, 200, 30]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        // A tiny HTTP server: /bg.png is the PNG, anything else is a 404.
        let files = Router::new().route("/bg.png", get(move || async move { png }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, files).await.unwrap() });

        let app = router(shared());
        let put = |url: String| {
            Request::put("/api/background/url")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::json!({ "url": url }).to_string()))
                .unwrap()
        };
        let (st, body) = call(&app, put(format!("{base}/bg.png"))).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        assert!(
            String::from_utf8(body)
                .unwrap()
                .contains("\"has_background_image\":true")
        );

        let (st, body) = call(&app, put(format!("{base}/missing.png"))).await;
        assert_eq!(st, StatusCode::BAD_GATEWAY);
        assert!(String::from_utf8(body).unwrap().contains("404"));
        assert_eq!(
            call(&app, put("file:///etc/passwd".into())).await.0,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn live_background_from_a_template() {
        use crate::live::{LocalTime, expand, now, slot_start};
        let mut png = Vec::new();
        image::RgbImage::from_pixel(16, 16, image::Rgb([10, 200, 30]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        // The current 10-minute slot isn't published yet; older ones are.
        let current = slot_start(now(), 10, LocalTime::at);
        let name = |t: i64| expand("{hh}-{mm}.png", &LocalTime::at(t)).unwrap();
        let unpublished = name(current);
        let files = Router::new().route(
            "/cam/{name}",
            get(
                move |axum::extract::Path(n): axum::extract::Path<String>| async move {
                    if n == unpublished {
                        Err(StatusCode::FORBIDDEN)
                    } else {
                        Ok(png)
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, files).await.unwrap() });

        let shared = shared();
        let app = router(shared.clone());
        let body = serde_json::json!({ "url": format!("{base}/cam/{{hh}}-{{mm}}.png"), "refresh_minutes": 10 });
        let req = Request::put("/api/background/url")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (st, body) = call(&app, req).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let live = shared
            .settings()
            .live_background
            .expect("live background set");
        assert_eq!(live.refresh_minutes, 10);
        let status = shared.status().live_background.unwrap();
        assert_eq!(status.slot, Some(current - 600));
        assert!(status.url.unwrap().ends_with(&name(current - 600)));

        // A bad placeholder is refused before downloading anything.
        let req = Request::put("/api/background/url")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"url":"https://x/{HH}.jpg","refresh_minutes":10}"#,
            ))
            .unwrap();
        assert_eq!(call(&app, req).await.0, StatusCode::BAD_REQUEST);
        assert!(shared.settings().live_background.is_some());

        // Uploading a file stops the refreshing.
        let req = Request::put("/api/background")
            .body(Body::from(
                shared.background().unwrap().thumbnail_jpeg.clone(),
            ))
            .unwrap();
        assert_eq!(call(&app, req).await.0, StatusCode::OK);
        assert!(shared.settings().live_background.is_none());
        assert!(shared.status().live_background.is_none());
    }

    #[tokio::test]
    async fn favorites() {
        let app = router(shared());
        let json = |method: &str, uri: &str, body: &str| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let (st, body) = call(
            &app,
            json(
                "POST",
                "/api/background/favorites",
                r#"{"url":"https://x/Cam/{hh}-{mm}.jpg","refresh_minutes":10}"#,
            ),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(list[0]["name"], "Cam");
        let id = list[0]["id"].as_u64().unwrap();
        let bad = json("POST", "/api/background/favorites", r#"{"url":"ftp://x"}"#);
        assert_eq!(call(&app, bad).await.0, StatusCode::BAD_REQUEST);

        let (st, body) = call(
            &app,
            Request::get("/api/background/favorites")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            list
        );

        // A folder; the favorite moved into it, renamed.
        let (st, body) = call(
            &app,
            json(
                "POST",
                "/api/background/favorites/folders",
                r#"{"name":"Cams"}"#,
            ),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let tree: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let folder = tree[1]["id"].as_u64().unwrap();
        assert_eq!(tree[1]["items"], serde_json::json!([]));
        let layout = format!(r#"[{{"id":{folder},"items":[{{"id":{id}}}]}}]"#);
        let (st, body) = call(
            &app,
            json("PUT", "/api/background/favorites/order", &layout),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let rename = json(
            "PATCH",
            &format!("/api/background/favorites/{id}"),
            r#"{"name":"Bastille"}"#,
        );
        let (_, body) = call(&app, rename).await;
        let tree: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(tree[0]["items"][0]["name"], "Bastille");
        // Not each one once: refused.
        let stale = json(
            "PUT",
            "/api/background/favorites/order",
            &format!(r#"[{{"id":{id}}}]"#),
        );
        assert_eq!(call(&app, stale).await.0, StatusCode::CONFLICT);

        let del = |id: u64| {
            Request::delete(format!("/api/background/favorites/{id}"))
                .body(Body::empty())
                .unwrap()
        };
        // Removing the folder removes what it contains.
        let (st, body) = call(&app, del(folder)).await;
        assert_eq!((st, &body[..]), (StatusCode::OK, &b"[]"[..]));
        assert_eq!(call(&app, del(id)).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn device_changes_apply_or_roll_back() {
        let app = router(shared());
        let (st, body) = call(
            &app,
            patch(r#"{"output": {"width": 1920, "height": 1080}}"#),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let cfg: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cfg["output"]["width"], 1920);

        // The (fake) video loop fails to open it: 409, nothing changed, not even other fields.
        let (st, body) = call(
            &app,
            patch(r#"{"camera": {"device": "/dev/zero"}, "blur_radius": 9}"#),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert!(String::from_utf8(body).unwrap().contains("cannot open"));
        let (_, body) = call(
            &app,
            Request::get("/api/config").body(Body::empty()).unwrap(),
        )
        .await;
        let cfg: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cfg["camera"]["device"], "/dev/null");
        assert_eq!(cfg["blur_radius"], 6);

        assert_eq!(
            call(&app, patch(r#"{"camera": {"width": 641}}"#)).await.0,
            StatusCode::BAD_REQUEST
        );
        let (st, body) = call(
            &app,
            Request::get("/api/devices").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let devices: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(devices["cameras"].is_array() && devices["outputs"].is_array());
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
    async fn decorations() {
        let app = router(shared());
        let get = |uri: &str| Request::get(uri).body(Body::empty()).unwrap();
        let (st, body) = call(&app, get("/api/decorations")).await;
        assert_eq!(st, StatusCode::OK);
        let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(list.as_array().unwrap().len() >= 5);
        let url = list[0]["url"].as_str().unwrap().to_string();
        let (st, svg) = call(&app, get(&url)).await;
        assert_eq!(st, StatusCode::OK);
        assert!(String::from_utf8(svg).unwrap().starts_with("<svg"));
        assert_eq!(
            call(&app, get("/decorations/nope.svg")).await.0,
            StatusCode::NOT_FOUND
        );

        let (st, body) = call(
            &app,
            patch(r#"{"decoration": {"styles": ["crown", "mustache"]}}"#),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let cfg: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            cfg["decoration"]["styles"],
            serde_json::json!(["crown", "mustache"])
        );
        assert_eq!(
            call(&app, patch(r#"{"decoration": {"styles": ["nope"]}}"#))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn user_decorations() {
        let dir = crate::persist::testutil::TempDir::new("api-deco");
        let app = router(shared_with(
            None,
            crate::stickers::Library::new(Some(dir.0.join(crate::stickers::FOLDER))),
        ));
        let get = |uri: &str| Request::get(uri).body(Body::empty()).unwrap();
        let json = |body: &[u8]| serde_json::from_slice::<serde_json::Value>(body).unwrap();
        let (_, body) = call(&app, get("/api/status")).await;
        assert!(
            json(&body)["decorations_folder"]
                .as_str()
                .unwrap()
                .ends_with("decorations")
        );

        // Not there yet: refused.
        assert_eq!(
            call(&app, patch(r#"{"decoration": {"styles": ["hat.png"]}}"#))
                .await
                .0,
            StatusCode::CONFLICT
        );
        let png = crate::stickers::tests::png(8, 4);
        let post = Request::post("/api/decorations?name=hat.png")
            .body(Body::from(png))
            .unwrap();
        let (st, body) = call(&app, post).await;
        assert_eq!(st, StatusCode::CREATED);
        let added = json(&body);
        assert_eq!(
            (added["id"].as_str(), added["custom"].as_bool()),
            (Some("hat.png"), Some(true))
        );
        let (_, body) = call(&app, get("/api/decorations")).await;
        assert_eq!(
            json(&body).as_array().unwrap().last().unwrap()["id"],
            "hat.png"
        );
        let (st, img) = call(&app, get("/decorations/custom/hat.png")).await;
        assert_eq!((st, &img[1..4]), (StatusCode::OK, &b"PNG"[..]));

        let (st, body) = call(
            &app,
            patch(
                r#"{"decoration": {"styles": ["hat.png", "crown"], "disabled": ["santa-hat"],
                    "custom": {"hat.png": {"place": "eyes", "size": 2.0, "shift": 0.25}}}}"#,
            ),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let d = &json(&body)["decoration"];
        assert_eq!(d["styles"], serde_json::json!(["crown", "hat.png"]));
        assert_eq!(d["custom"]["hat.png"]["place"], "eyes");
        // Built-in ones can't be placed, nor sizes go out of range.
        for bad in [
            r#"{"decoration": {"custom": {"crown": {"place": "eyes"}}}}"#,
            r#"{"decoration": {"custom": {"hat.png": {"place": "eyes", "size": 20}}}}"#,
        ] {
            assert_eq!(call(&app, patch(bad)).await.0, StatusCode::BAD_REQUEST);
        }

        let del = |id: &str| {
            Request::delete(format!("/api/decorations/{id}"))
                .body(Body::empty())
                .unwrap()
        };
        assert_eq!(call(&app, del("crown")).await.0, StatusCode::BAD_REQUEST);
        let (st, body) = call(&app, del("hat.png")).await;
        assert_eq!(st, StatusCode::OK);
        let d = &json(&body)["decoration"];
        assert_eq!(d["styles"], serde_json::json!(["crown"]));
        assert_eq!(d["custom"], serde_json::json!({}));
        assert_eq!(call(&app, del("hat.png")).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn stickers_list_images_with_their_tags() {
        let app = router(shared());
        let get = || Request::get("/api/stickers").body(Body::empty()).unwrap();
        let (st, body) = call(&app, get()).await;
        assert_eq!(st, StatusCode::OK);
        let lib: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let all_tags = |extra: &[&str]| {
            let mut t = vec!["desk", "fun", "maneki-neko", "plant", "retro", "seasonal"];
            t.extend(extra);
            t.sort();
            serde_json::json!(t)
        };
        assert_eq!(lib["images"].as_array().unwrap().len(), 30);
        assert_eq!(lib["images"][1]["id"], "kuro");
        assert_eq!(lib["images"][1]["tags"], serde_json::json!(["maneki-neko"]));
        assert_eq!(lib["images"][12]["tags"], serde_json::json!(["plant"]));
        assert_eq!(lib["tags"], all_tags(&[]));
        // Tags changed through the configuration show up in the list.
        let (st, _) = call(
            &app,
            patch(r#"{"stickers": {"tags": {"kuro": ["Black", "maneki-neko"]}}}"#),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let lib: serde_json::Value = serde_json::from_slice(&call(&app, get()).await.1).unwrap();
        assert_eq!(
            lib["images"][1]["tags"],
            serde_json::json!(["black", "maneki-neko"])
        );
        assert_eq!(lib["tags"], all_tags(&["black"]));
        // Two stickers, one random; an unknown image is refused.
        let two = r#"{"stickers": {"enabled": true, "items": [
            {"id": 1, "x": 0.1, "y": 0.1, "size": 0.3, "wave": true, "image": "kin"},
            {"id": 2, "x": 0.6, "y": 0.5, "size": 0.3, "wave": false, "image": "kuro",
             "random": true, "tags": ["black"]}]}}"#;
        let (st, body) = call(&app, patch(two)).await;
        assert_eq!(st, StatusCode::OK);
        let cfg: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            cfg["stickers"]["items"][1]["tags"],
            serde_json::json!(["black"])
        );
        let bad = r#"{"stickers": {"update": [{"id": 1, "image": "nope.png"}]}}"#;
        assert_eq!(call(&app, patch(bad)).await.0, StatusCode::CONFLICT);
        let svg = Request::get("/stickers/kuro.svg")
            .body(Body::empty())
            .unwrap();
        assert_eq!(call(&app, svg).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn images_are_added_last_and_can_be_reordered() {
        let dir = crate::persist::testutil::TempDir::new("api-order");
        std::fs::create_dir_all(&dir.0).unwrap();
        let app = router(shared_with(
            None,
            crate::stickers::Library::new(Some(dir.0.clone())),
        ));
        let ids = |body: &[u8]| -> Vec<String> {
            let lib: serde_json::Value = serde_json::from_slice(body).unwrap();
            lib["images"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap().to_string())
                .collect()
        };
        let get = || Request::get("/api/stickers").body(Body::empty()).unwrap();
        let add = |name: &str| {
            Request::post(format!("/api/stickers?name={name}"))
                .body(Body::from(crate::stickers::tests::png(2, 2)))
                .unwrap()
        };
        // "zebra" then "apple": sorted by name, "apple" would come before "zebra".
        assert_eq!(call(&app, add("zebra.png")).await.0, StatusCode::CREATED);
        assert_eq!(call(&app, add("apple.png")).await.0, StatusCode::CREATED);
        let list = ids(&call(&app, get()).await.1);
        assert_eq!(list.len(), 32);
        assert_eq!(list[30..], ["zebra.png", "apple.png"]);
        // Reordered: the images named first, the others after them.
        let (st, _) = call(
            &app,
            patch(r#"{"stickers": {"order": ["apple.png", "kuro", "apple.png"]}}"#),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let list = ids(&call(&app, get()).await.1);
        assert_eq!(list[..3], ["apple.png", "kuro", "classic"]);
        assert_eq!(list.len(), 32);
        // The first image switched on replaces a deleted one; it leaves the order.
        let one = r#"{"stickers": {"items": [
            {"id": 1, "x": 0.1, "y": 0.1, "size": 0.3, "wave": true, "image": "zebra.png"}],
            "disabled": ["apple.png"]}}"#;
        assert_eq!(call(&app, patch(one)).await.0, StatusCode::OK);
        let del = Request::delete("/api/stickers/zebra.png")
            .body(Body::empty())
            .unwrap();
        let (st, body) = call(&app, del).await;
        assert_eq!(st, StatusCode::OK);
        let cfg: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cfg["stickers"]["items"][0]["image"], "kuro");
        assert_eq!(cfg["stickers"]["order"][0], "apple.png");
        assert!(
            !cfg["stickers"]["order"]
                .as_array()
                .unwrap()
                .contains(&"zebra.png".into())
        );
        let bad = r#"{"stickers": {"order": [""]}}"#;
        assert_eq!(call(&app, patch(bad)).await.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn features_switch_off_and_back_to_their_defaults() {
        let app = router(shared());
        let (st, body) = call(
            &app,
            patch(r#"{"features": {"background_image": false, "stickers": false}}"#),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let cfg: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cfg["features"]["background_image"], false);
        // Switched off: refused.
        let upload = Request::put("/api/background")
            .body(Body::from(vec![1u8; 10]))
            .unwrap();
        assert_eq!(call(&app, upload).await.0, StatusCode::CONFLICT);
        let link = Request::put("/api/background/url")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"url": "https://example.com/a.jpg"}"#))
            .unwrap();
        assert_eq!(call(&app, link).await.0, StatusCode::CONFLICT);
        for p in [r#"{"mode": "image"}"#, r#"{"stickers": {"enabled": true}}"#] {
            assert_eq!(call(&app, patch(p)).await.0, StatusCode::CONFLICT, "{p}");
        }
        assert_eq!(
            call(&app, patch(r#"{"features": {"nope": true}}"#)).await.0,
            StatusCode::BAD_REQUEST
        );
        // Back to the defaults: the effects on, the face detector's debug off.
        let reset = Request::delete("/api/features")
            .body(Body::empty())
            .unwrap();
        let (st, body) = call(&app, reset).await;
        assert_eq!(st, StatusCode::OK);
        let cfg: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            cfg["features"],
            serde_json::json!({
                "blur": true,
                "background_image": true,
                "background_links": true,
                "stickers": true,
                "face_decorations": true,
                "face_debug": false,
                "model_choice": false,
                "title_bar": false,
                "status_panel": false
            })
        );
        assert_eq!(
            call(&app, patch(r#"{"decoration": {"styles": ["crown"]}}"#))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, patch(r#"{"decoration": {"debug": true}}"#))
                .await
                .0,
            StatusCode::CONFLICT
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
            "/api/devices",
            "/api/decorations",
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
        sh.publish_preview(8, 4, &[128u8; 8 * 4 * 2]);
        let (st, jpeg) = call(
            &router(sh),
            Request::get("/api/preview").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
    }
}
