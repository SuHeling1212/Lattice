use super::{describe_value, Host, BODY_LIMIT};
use crate::{gui, ErrorKind, ProgramStatus, Value};
use serde_json::{json, Value as Json};
use std::{
    io::{self, Read},
    net::{SocketAddr, TcpListener},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};
use tiny_http::{Header, Method, Request, Response, Server};

const BRIDGE_LIMIT: usize = 512 * 1024;

pub struct ApiServer {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    host: Host,
}

impl ApiServer {
    pub fn bind(
        host: Host,
        address: SocketAddr,
        token: String,
        page: Option<String>,
    ) -> io::Result<Self> {
        if !address.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Lattice listens on loopback only",
            ));
        }
        if token.len() < 24 || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "LATTICE_API_TOKEN must contain at least 24 printable non-space ASCII characters",
            ));
        }
        let listener = TcpListener::bind(address)?;
        let address = listener.local_addr()?;
        let server = Server::from_listener(listener, None).map_err(io::Error::other)?;
        let stop = Arc::new(AtomicBool::new(false));
        let config = Arc::new(Config {
            host: host.clone(),
            origin: format!("http://{address}"),
            authority: address.to_string(),
            authorization: format!("Bearer {token}"),
            page: page.map(|html| {
                html.replacen(
                    "<div id=\"root\">",
                    "<div id=\"root\" data-lattice-host=\"true\">",
                    1,
                )
            }),
        });
        let guard = Self {
            address,
            stop: stop.clone(),
            host: host.clone(),
        };
        let server = Arc::new(server);
        for number in 0..4 {
            let (server, config, stop) = (server.clone(), config.clone(), stop.clone());
            thread::Builder::new()
                .name(format!("lattice-api-{number}"))
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        match server.recv_timeout(Duration::from_millis(250)) {
                            Ok(Some(request)) => handle(request, &config),
                            Ok(None) => {}
                            Err(_) => break,
                        }
                    }
                })?;
        }
        host.lock().api_origin = Some(config.origin.clone());
        Ok(guard)
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for ApiServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let mut state = self.host.lock();
        if state.api_origin.as_deref() == Some(&format!("http://{}", self.address)) {
            state.api_origin = None;
        }
    }
}

struct Config {
    host: Host,
    origin: String,
    authority: String,
    authorization: String,
    page: Option<String>,
}

fn handle(mut request: Request, config: &Config) {
    let path = request.url().to_owned();
    if header(&request, "Host") != Some(config.authority.as_str()) {
        return reply(
            request,
            421,
            message("InvalidHost", "use the listening address"),
        );
    }
    if path == "/" && request.method() == &Method::Get {
        if let Some(page) = &config.page {
            let response = Response::from_string(page)
                .with_header(make_header("Content-Type", "text/html; charset=utf-8"))
                .with_header(make_header("X-Frame-Options", "DENY"))
                .with_header(make_header("Cache-Control", "no-store"));
            let _ = request.respond(response);
            return;
        }
    }
    if path == "/_lattice/workbook" && request.method() == &Method::Post && config.page.is_some() {
        if header(&request, "Origin") != Some(config.origin.as_str())
            || header(&request, "X-Lattice-Workbook") != Some("1")
        {
            return reply(
                request,
                403,
                message("Forbidden", "workbook requests must come from this page"),
            );
        }
        return match body(&mut request, BRIDGE_LIMIT) {
            Ok(bytes) => reply(request, 200, config.host.dispatch_gui(&bytes)),
            Err((status, error)) => reply(request, status, error),
        };
    }
    if !path.starts_with("/api/v1/") {
        return reply(request, 404, message("NotFound", "unknown route"));
    }
    if !header(&request, "Authorization")
        .is_some_and(|actual| token_eq(actual, &config.authorization))
    {
        return reply(
            request,
            401,
            message("Unauthorized", "bearer token required"),
        );
    }

    let route: Vec<_> = path.trim_start_matches('/').split('/').collect();
    let (status, response) = match (request.method(), route.as_slice()) {
        (&Method::Get, ["api", "v1", "runs", id]) => {
            let state = config.host.lock();
            let result = id
                .parse()
                .ok()
                .map_or(Json::Null, |id| config.host.describe_job(&state, id));
            if result.is_null() {
                (404, message("NotFound", "unknown run"))
            } else {
                (200, result)
            }
        }
        (&Method::Get, ["api", "v1", "cells", x, y]) => {
            let state = config.host.lock();
            match cell(state.book.grid(), x, y) {
                Some(cell) => (
                    200,
                    json!({
                        "cell": [cell.x(), cell.y()],
                        "status": state.book.grid().program_status(cell).ok().map(ProgramStatus::as_str),
                        "has_result": state.book.grid().program_has_result(cell),
                        "value": describe_value(&state.book.grid().get(cell).expect("validated cell")),
                        "error": state.book.grid().program_error(cell).ok().flatten().map(gui::describe_error),
                    }),
                ),
                None => (
                    400,
                    message("InvalidCoordinate", "expected positive x and y"),
                ),
            }
        }
        (&Method::Post, ["api", "v1", "programs", x, y, "runs"]) => {
            match body(&mut request, BODY_LIMIT) {
                Ok(bytes) => launch(config, x, y, &bytes),
                Err(error) => error,
            }
        }
        _ => (404, message("NotFound", "unknown route")),
    };
    reply(request, status, response);
}

fn launch(config: &Config, x: &str, y: &str, bytes: &[u8]) -> (u16, Json) {
    let input = if bytes.is_empty() {
        Value::Null
    } else {
        match serde_json::from_slice::<Json>(bytes) {
            Ok(_) => Value::Text(std::str::from_utf8(bytes).expect("validated JSON").into()),
            Err(error) => return (400, message("InvalidJson", error.to_string())),
        }
    };
    let mut state = config.host.lock();
    let Some(cell) = cell(state.book.grid(), x, y) else {
        return (
            400,
            message("InvalidCoordinate", "expected positive x and y"),
        );
    };
    if state.book.grid().program_status(cell).is_err() {
        return (404, message("NotFound", "cell has no Program"));
    }
    match config.host.start(&mut state, cell, input, "api") {
        Ok(id) => (202, config.host.describe_job(&state, id)),
        Err(error) => (
            if error.kind == ErrorKind::ResourceLimit {
                429
            } else {
                409
            },
            json!({"error": gui::describe_error(&error)}),
        ),
    }
}

fn cell(book: &crate::Workbook, x: &str, y: &str) -> Option<crate::Cell> {
    book.cell(x.parse().ok()?, y.parse().ok()?).ok()
}

fn body(request: &mut Request, max: usize) -> Result<Vec<u8>, (u16, Json)> {
    if request.body_length().is_some_and(|length| length > max) {
        return Err((413, message("ResourceLimit", "request body is too large")));
    }
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| (400, message("InvalidBody", error.to_string())))?;
    if bytes.len() > max {
        return Err((413, message("ResourceLimit", "request body is too large")));
    }
    Ok(bytes)
}

fn token_eq(actual: &str, expected: &str) -> bool {
    if actual.len() != expected.len() {
        return false;
    }
    actual
        .bytes()
        .zip(expected.bytes())
        .fold(0, |diff, (a, b)| diff | (a ^ b))
        == 0
}

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

fn message(kind: &str, text: impl Into<String>) -> Json {
    json!({"error": {"kind": kind, "message": text.into()}})
}

fn make_header(field: &str, value: &str) -> Header {
    Header::from_bytes(field.as_bytes(), value.as_bytes()).expect("constant response header")
}

fn reply(request: Request, status: u16, body: Json) {
    let response = Response::from_string(body.to_string())
        .with_status_code(status)
        .with_header(make_header(
            "Content-Type",
            "application/json; charset=utf-8",
        ))
        .with_header(make_header("Cache-Control", "no-store"));
    let _ = request.respond(response);
}
