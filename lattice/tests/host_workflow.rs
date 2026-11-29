#![cfg(not(target_arch = "wasm32"))]

use lattice::{
    host::{ApiServer, Host},
    Workbook,
};
use serde_json::{json, Value};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tiny_http::{Response, Server};

const TOKEN: &str = "a-local-token-used-by-tests-only";

struct Client {
    api: ApiServer,
    agent: ureq::Agent,
}

impl Client {
    fn new(host: Host) -> Self {
        let api =
            ApiServer::bind(host, "127.0.0.1:0".parse().unwrap(), TOKEN.into(), None).unwrap();
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(2)))
            .build()
            .new_agent();
        Self { api, agent }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}/api/v1/{path}", self.api.address())
    }

    fn get(&self, path: &str) -> (u16, Value) {
        let response = self
            .agent
            .get(self.url(path))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .call()
            .unwrap();
        decode(response)
    }

    fn launch(&self, x: u32, y: u32, input: &str) -> (u16, Value) {
        let response = self
            .agent
            .post(self.url(&format!("programs/{x}/{y}/runs")))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .header("Content-Type", "application/json")
            .send(input)
            .unwrap();
        decode(response)
    }

    fn terminal(&self, id: &Value) -> Value {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let (status, response) = self.get(&format!("runs/{id}"));
            assert_eq!(status, 200, "{response}");
            if matches!(response["status"].as_str(), Some("failed" | "succeeded")) {
                return response;
            }
            assert!(Instant::now() < deadline, "{response}");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn decode(mut response: ureq::http::Response<ureq::Body>) -> (u16, Value) {
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().unwrap();
    (status, serde_json::from_str(&body).unwrap())
}

fn grid(host: &Host, mut action: Value) -> Value {
    action["selected"] = json!([3, 1]);
    action["origin"] = json!([1, 1]);
    action["width"] = json!(8);
    action["height"] = json!(3);
    host.dispatch_gui(&serde_json::to_vec(&action).unwrap())
}

#[test]
fn api_http_wait_and_grid_share_one_live_workbook() {
    let remote = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/value", remote.server_addr().to_ip().unwrap());
    let (arrived, request_seen) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let mock = thread::spawn(move || {
        let mut request = remote
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(request.method(), &tiny_http::Method::Post);
        let mut text = String::new();
        request.as_reader().read_to_string(&mut text).unwrap();
        assert_eq!(text, "{\"query\":3}");
        arrived.send(()).unwrap();
        released.recv_timeout(Duration::from_secs(8)).unwrap();
        request
            .respond(Response::from_string("{\"value\":25e-1}").with_status_code(201))
            .unwrap();
    });

    let mut book = Workbook::default();
    book.create_program(book.cell(1, 1).unwrap(), &format!(
        "response = workflow.httpPost(\"{url}\", \"{{\\\"query\\\":3}}\")\nreturn workflow.json(response[1], [\"value\"]) + response[0]"
    )).unwrap();
    book.create_program(book.cell(2, 1).unwrap(),
        "factor = workflow.json(workflow.input(), [\"batch\", 0])\nreturn workflow.wait(grid.cell(1, 1)) * factor"
    ).unwrap();
    let dependent = book.cell(4, 1).unwrap();
    book.create_program(dependent, "return grid.cell(2, 1).get()")
        .unwrap();
    book.set_program_mode(dependent, lattice::ProgramMode::Reactive)
        .unwrap();

    let host = Host::new(book);
    let client = Client::new(host.clone());
    let unauthenticated = client.agent.get(client.url("cells/1/1")).call().unwrap();
    assert_eq!(unauthenticated.status(), 401);
    assert_eq!(client.launch(2, 1, "{").0, 400);
    assert_eq!(client.launch(4, 1, "{}").0, 409);
    let (accepted, started) = client.launch(2, 1, "{\"batch\":[2]}");
    assert_eq!(accepted, 202, "{started}");
    request_seen.recv_timeout(Duration::from_secs(3)).unwrap();
    let waiting = client.get(&format!("runs/{}", started["id"])).1;
    assert_eq!(waiting["waiting"]["cell"], json!([1, 1]));
    let child_id = &waiting["waiting"]["id"];
    assert_eq!(
        client.get(&format!("runs/{child_id}")).1["waiting"]["kind"],
        "http"
    );
    assert_eq!(client.launch(2, 1, "{}").0, 409);
    assert!(grid(&host, json!({"action":"set", "kind":"number", "text":"9"}))["error"].is_null());
    // External effects can outlive the evaluator's five-second CPU time budget.
    thread::sleep(Duration::from_millis(5_100));
    release.send(()).unwrap();
    let completed = client.terminal(&started["id"]);
    assert_eq!(
        completed["result"],
        json!({"kind":"number", "value":"407"}),
        "{completed}"
    );
    assert_eq!(client.get("cells/3/1").1["value"]["value"], "9");
    assert_eq!(client.get("cells/4/1").1["value"]["value"], "407");
    let visible = grid(&host, json!({"action":"initialize"}));
    assert_eq!(visible["selected"]["value"], "9");
    assert!(visible["host_runs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|run| run["trigger"] == "api"));
    mock.join().unwrap();
}

#[test]
fn wait_cycles_fail_and_uncommitted_writes_are_discarded() {
    let mut book = Workbook::default();
    book.create_program(
        book.cell(1, 1).unwrap(),
        "grid.cell(3, 1).set(33)\nreturn workflow.wait(2, 1)",
    )
    .unwrap();
    book.create_program(book.cell(2, 1).unwrap(), "return workflow.wait(1, 1)")
        .unwrap();
    book.create_program(book.cell(4, 1).unwrap(), "return workflow.wait(4, 1)")
        .unwrap();
    let host = Host::new(book);
    let client = Client::new(host);
    let run = client.launch(1, 1, "").1;
    let failure = client.terminal(&run["id"]);
    assert_eq!(failure["error"]["kind"], "WorkflowDeadlock", "{failure}");
    assert_eq!(failure["error"]["message"], "(2, 1) → (1, 1) → (2, 1)");
    assert_eq!(client.get("cells/3/1").1["value"]["kind"], "null");
    let run = client.launch(4, 1, "").1;
    assert_eq!(
        client.terminal(&run["id"])["error"]["message"],
        "(4, 1) → (4, 1)"
    );
}

#[test]
fn cell_conflict_does_not_overwrite_concurrent_edits_or_last_result() {
    let remote = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/value", remote.server_addr().to_ip().unwrap());
    let (arrived, request_seen) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let mock = thread::spawn(move || {
        let request = remote
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        arrived.send(()).unwrap();
        released.recv_timeout(Duration::from_secs(3)).unwrap();
        request.respond(Response::from_string("ok")).unwrap();
    });
    let mut book = Workbook::default();
    let program = book.cell(1, 1).unwrap();
    book.create_program(program, "return 10").unwrap();
    book.run(program).unwrap();
    book.replace_program_source(
        program,
        &format!("grid.cell(3, 1).set(11)\nworkflow.httpGet(\"{url}\")\nreturn 12"),
    )
    .unwrap();

    let host = Host::new(book);
    let client = Client::new(host.clone());
    let started = client.launch(1, 1, "").1;
    request_seen.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(grid(&host, json!({"action":"set", "kind":"number", "text":"17"}))["error"].is_null());
    release.send(()).unwrap();
    let completed = client.terminal(&started["id"]);
    assert_eq!(
        completed["error"]["kind"], "WorkflowConflict",
        "{completed}"
    );
    assert_eq!(client.get("cells/3/1").1["value"]["value"], "17");
    assert_eq!(client.get("cells/1/1").1["value"]["value"], "10");
    mock.join().unwrap();
}
