use esp_idf_svc::http::server::{Configuration, EspHttpServer};
use esp_idf_svc::io::Write;

pub type RunningServer = EspHttpServer<'static>;

pub fn start() -> Result<RunningServer, &'static str> {
    let mut server = EspHttpServer::new(&Configuration {
        stack_size: 8192,
        max_uri_handlers: 4,
        ..Default::default()
    }).map_err(|_| "HTTP server initialization failed")?;

    server.fn_handler("/", esp_idf_svc::http::Method::Get, |request| {
        let mut response = request.into_ok_response()?;
        response.write_all(crate::web_ui::INDEX_HTML.as_bytes())
    }).map_err(|_| "failed to register dashboard route")?;

    server.fn_handler("/api/stats", esp_idf_svc::http::Method::Get, |request| {
        let body = crate::sys_stats::json();
        let mut response = request.into_response(200, Some("application/json"), &[])?;
        response.write_all(body.as_bytes())
    }).map_err(|_| "failed to register stats route")?;

    server.fn_handler("/health", esp_idf_svc::http::Method::Get, |request| {
        let mut response = request.into_ok_response()?;
        response.write_all(b"ok")
    }).map_err(|_| "failed to register health route")?;
    Ok(server)
}
