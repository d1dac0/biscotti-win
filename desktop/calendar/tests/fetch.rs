//! `fetch_calendar` against a scripted localhost HTTP server: redirect
//! handling, per-hop validation and error reporting.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use biscotti_calendar::providers::fetch_calendar;
use url::Url;

struct Exchange {
    status: u16,
    location: Option<String>,
    body: String,
}

struct FakeServer {
    url: String,
    handle: JoinHandle<Vec<String>>,
}

impl FakeServer {
    fn spawn(exchanges: Vec<Exchange>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let expected = exchanges.len();
        let handle = thread::spawn(move || {
            let mut seen = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while seen.len() < expected && Instant::now() < deadline {
                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(_) => {
                        thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            content_length = value.trim().parse().unwrap();
                        }
                    }
                }
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).unwrap();
                seen.push(request_line.trim().to_string());

                let exchange = &exchanges[seen.len() - 1];
                let mut response = format!(
                    "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                    exchange.status,
                    exchange.body.len()
                );
                if let Some(location) = &exchange.location {
                    response.push_str(&format!("Location: {location}\r\n"));
                }
                response.push_str("\r\n");
                response.push_str(&exchange.body);
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            seen
        });
        Self { url, handle }
    }

    fn finish(self) -> Vec<String> {
        self.handle.join().unwrap()
    }
}

fn exchange(status: u16, location: Option<&str>, body: &str) -> Exchange {
    Exchange {
        status,
        location: location.map(str::to_string),
        body: body.to_string(),
    }
}

const ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261207T140000Z\r\nDTEND:20261207T150000Z\r\nSUMMARY:Sync\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().redirects(0).build()
}

fn allow_all(url: &Url) -> biscotti_calendar::Result<Url> {
    Ok(url.clone())
}

#[test]
fn follows_a_validated_redirect() {
    let server = FakeServer::spawn(vec![
        exchange(302, Some("/moved.ics"), ""),
        exchange(200, None, ICS),
    ]);
    let start = Url::parse(&format!("{}/start.ics", server.url)).unwrap();
    let text = fetch_calendar(&agent(), &start, &allow_all).unwrap();
    assert!(text.contains("BEGIN:VCALENDAR"));
    let requests = server.finish();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].contains("/start.ics"));
    assert!(requests[1].contains("/moved.ics"));
}

#[test]
fn a_rejected_redirect_stops_before_the_next_request() {
    let server = FakeServer::spawn(vec![exchange(302, Some("/evil.ics"), "")]);
    let start = Url::parse(&format!("{}/start.ics", server.url)).unwrap();
    let error = fetch_calendar(&agent(), &start, &|url: &Url| {
        if url.path() == "/evil.ics" {
            Err(biscotti_calendar::CalendarError::Provider(
                "blocked host".to_string(),
            ))
        } else {
            Ok(url.clone())
        }
    })
    .unwrap_err();
    assert!(error.to_string().contains("blocked host"));
    assert_eq!(server.finish().len(), 1);
}

#[test]
fn the_start_url_is_validated_too() {
    let start = Url::parse("http://127.0.0.1:1/start.ics").unwrap();
    let error = fetch_calendar(&agent(), &start, &|_: &Url| {
        Err(biscotti_calendar::CalendarError::Provider(
            "bad start".to_string(),
        ))
    })
    .unwrap_err();
    assert!(error.to_string().contains("bad start"));
}

#[test]
fn an_http_error_is_reported() {
    let server = FakeServer::spawn(vec![exchange(404, None, "nope")]);
    let start = Url::parse(&format!("{}/gone.ics", server.url)).unwrap();
    let error = fetch_calendar(&agent(), &start, &allow_all).unwrap_err();
    assert!(error.to_string().contains("404"));
    server.finish();
}

#[test]
fn redirect_loops_are_bounded() {
    let server = FakeServer::spawn(vec![
        exchange(302, Some("/again.ics"), ""),
        exchange(302, Some("/again.ics"), ""),
        exchange(302, Some("/again.ics"), ""),
        exchange(302, Some("/again.ics"), ""),
    ]);
    let start = Url::parse(&format!("{}/start.ics", server.url)).unwrap();
    let error = fetch_calendar(&agent(), &start, &allow_all).unwrap_err();
    assert!(error.to_string().contains("redirect"));
    server.finish();
}

#[test]
fn a_missing_location_header_is_an_error() {
    let server = FakeServer::spawn(vec![exchange(302, None, "")]);
    let start = Url::parse(&format!("{}/start.ics", server.url)).unwrap();
    let error = fetch_calendar(&agent(), &start, &allow_all).unwrap_err();
    assert!(error.to_string().contains("redirect"));
    server.finish();
}
