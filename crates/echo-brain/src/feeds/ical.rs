//! Fetching and parsing a read-only iCalendar feed.

use crate::http::{HttpClient, HttpError};
use echo_core::ics::{self, Calendar};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Offline,
    Refused,
    NotACalendar,
    Cancelled,
}

pub fn fetch(client: &HttpClient, address: &str) -> Result<Calendar, Problem> {
    let bytes = client.get_bytes(address, &[]).map_err(classify_http)?;
    let text = String::from_utf8_lossy(&bytes);
    ics::parse(&text).map_err(|_| Problem::NotACalendar)
}

fn classify_http(err: HttpError) -> Problem {
    match err {
        HttpError::Cancelled => Problem::Cancelled,
        HttpError::Status { status, .. } if (400..500).contains(&status) => Problem::Refused,
        HttpError::Status { .. } | HttpError::Network(_) | HttpError::Timeout | HttpError::Protocol(_) => {
            Problem::Offline
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{CancelToken, HttpConfig};
    use echo_core::ics::Date;
    use std::io::{self, BufRead, BufReader, Write};
    use std::net::{Shutdown, TcpListener};

    const SAMPLE_ICS: &str = "\
BEGIN:VCALENDAR\r\n\
X-WR-CALNAME:Mock Cal\r\n\
BEGIN:VEVENT\r\n\
UID:1@example.com\r\n\
DTSTART:20260315T090000Z\r\n\
DURATION:PT1H\r\n\
SUMMARY:Standup\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    fn mock_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let path = {
                    let mut reader = BufReader::new(&mut stream);
                    let mut first = String::new();
                    let _ = reader.read_line(&mut first);
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                    }
                    first.split(' ').nth(1).unwrap_or("").to_string()
                };
                let (status, body) = match path.as_str() {
                    "/ok.ics" => ("200 OK", SAMPLE_ICS),
                    "/bad.ics" => ("200 OK", "<html>not a calendar</html>"),
                    "/401" => ("401 Unauthorized", ""),
                    "/403" => ("403 Forbidden", ""),
                    "/404" => ("404 Not Found", ""),
                    "/410" => ("410 Gone", ""),
                    "/429" => ("429 Too Many Requests", ""),
                    "/500" => ("500 Internal Server Error", ""),
                    _ => ("503 Service Unavailable", ""),
                };
                let resp =
                    format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Write);
                let _ = io::copy(&mut stream, &mut io::sink());
            }
        });
        base
    }

    #[test]
    fn maps_http_statuses_and_calendar_parsing() {
        let base = mock_server();
        let client = HttpClient::new(&HttpConfig::default());

        let cal = fetch(&client, &format!("{base}ok.ics")).unwrap();
        assert_eq!(cal.name(), "Mock Cal");
        let evs = cal.between(Date::new(2026, 3, 15), Date::new(2026, 3, 16), &|_| 0);
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].title, "Standup");

        assert_eq!(fetch(&client, &format!("{base}bad.ics")).unwrap_err(), Problem::NotACalendar);

        for path in ["401", "403", "404", "410", "429"] {
            assert_eq!(fetch(&client, &format!("{base}{path}")).unwrap_err(), Problem::Refused, "{path}");
        }
        for path in ["500", "503"] {
            assert_eq!(fetch(&client, &format!("{base}{path}")).unwrap_err(), Problem::Offline, "{path}");
        }

        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_url = format!("http://{}/ok.ics", dead.local_addr().unwrap());
        drop(dead);
        assert_eq!(fetch(&client, &dead_url).unwrap_err(), Problem::Offline);

        let cancel = CancelToken::new();
        let cancelled_client = HttpClient::with_token(&HttpConfig::default(), cancel.clone());
        cancel.cancel();
        assert_eq!(fetch(&cancelled_client, &format!("{base}ok.ics")).unwrap_err(), Problem::Cancelled);

        let https_only = HttpClient::new(&HttpConfig { https_only: true, ..HttpConfig::default() });
        assert_eq!(fetch(&https_only, &format!("{base}ok.ics")).unwrap_err(), Problem::Offline);
    }
}
