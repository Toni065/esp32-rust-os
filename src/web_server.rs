use esp_idf_svc::{
    http::{
        server::{Configuration, EspHttpServer},
        Method,
    },
    io::Write,
};
use std::{thread, time::Duration};

pub type RunningServer = EspHttpServer<'static>;

pub fn start() -> Result<RunningServer, String> {
    let mut server = EspHttpServer::new(&Configuration {
        http_port: crate::config::HTTP_PORT,
        stack_size: 16384,
        max_uri_handlers: 8,
        ..Default::default()
    })
    .map_err(|e| format!("HTTP server initialization: {e}"))?;

    server
        .fn_handler("/", Method::Get, |request| {
            let mut response = request.into_response(
                200,
                Some("text/html; charset=utf-8"),
                &[("Cache-Control", "no-store")],
            )?;
            response.write_all(crate::web_ui::INDEX_HTML.as_bytes())
        })
        .map_err(|e| format!("register dashboard route: {e}"))?;

    server
        .fn_handler("/api/stats", Method::Get, |request| {
            let body = crate::sys_stats::json();
            let mut response = request.into_response(
                200,
                Some("application/json"),
                &[("Cache-Control", "no-store")],
            )?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register stats route: {e}"))?;

    server
        .fn_handler("/api/health", Method::Get, |request| {
            let body = crate::sys_stats::health_json();
            let mut response = request.into_response(
                200,
                Some("application/json"),
                &[("Cache-Control", "no-store")],
            )?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register health route: {e}"))?;

    server
        .fn_handler("/api/reboot", Method::Post, |mut request| {
            let mut body = [0u8; 16];
            let count = request.read(&mut body)?;
            if &body[..count] != b"REBOOT" {
                let mut response = request.into_response(400, Some("text/plain"), &[])?;
                return response.write_all(b"POST body must be REBOOT");
            }
            let mut response = request.into_response(202, Some("application/json"), &[])?;
            response.write_all(b"{\"status\":\"rebooting\"}")?;
            thread::spawn(|| {
                thread::sleep(Duration::from_millis(700));
                unsafe {
                    esp_idf_sys::esp_restart();
                }
            });
            Ok(())
        })
        .map_err(|e| format!("register reboot route: {e}"))?;

    server
        .fn_handler("/health", Method::Get, |request| {
            let mut response = request.into_ok_response()?;
            response.write_all(b"ok")
        })
        .map_err(|e| format!("register legacy health route: {e}"))?;
    Ok(server)
}
