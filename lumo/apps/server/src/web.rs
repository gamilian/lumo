use axum::{
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
#[cfg(feature = "webui")]
pub async fn page(uri: Uri) -> Response {
    static WEB: include_dir::Dir<'static> =
        include_dir::include_dir!("$CARGO_MANIFEST_DIR/../web/dist");
    let path = match uri.path() {
        "/" => "index.html",
        s => s.trim_start_matches('/'),
    };
    let Some(file) = WEB.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    (
        [(axum::http::header::CONTENT_TYPE, mime.essence_str())],
        file.contents(),
    )
        .into_response()
}
#[cfg(not(feature = "webui"))]
pub async fn page(_: Uri) -> Response {
    (
        StatusCode::NOT_FOUND,
        "WebUI 未嵌入，请运行 pnpm run bundle:server",
    )
        .into_response()
}
