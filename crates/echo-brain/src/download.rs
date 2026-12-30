//! The download transport over the shared HTTP client.

use echo_core::download::{Response, Transport};

use crate::http::{CancelToken, HttpClient, HttpConfig};

pub struct HttpTransport {
    client: HttpClient,
}

impl HttpTransport {
    /// Cancelling `token` also wakes a blocked read.
    pub fn new(token: CancelToken) -> Self {
        // Large files: no total limit, only the idle one.
        Self { client: HttpClient::with_token(&HttpConfig::streaming(), token) }
    }
}

impl Transport for HttpTransport {
    fn get(&self, url: &str, offset: u64) -> Result<Response, String> {
        let (status, range_start, content_length, body) =
            self.client.get_range_with_length(url, offset).map_err(|e| e.to_string())?;
        Ok(Response { status, range_start, content_length, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::download::{download, Asset};
    use std::io::{self, BufRead, BufReader, Write};
    use std::net::{Shutdown, TcpListener};
    use std::time::Duration;

    const DATA: &[u8] = b"resumable download body served by a local test server";

    /// One request per connection: `/redirect` moves to `/file`, which honours `Range`.
    /// The first `/file` answer (no `Range`) is cut after 20 bytes.
    fn serve() -> (String, std::thread::JoinHandle<Vec<Option<u64>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut ranges = Vec::new();
            for stream in listener.incoming().take(4) {
                let mut stream = stream.unwrap();
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                // Never read through `try_clone()`: with a second handle on the socket, Windows
                // now and then reset the connection on close and the cut body was lost.
                let (first, range) = {
                    let mut reader = BufReader::new(&mut stream);
                    let (mut first, mut range) = (String::new(), None);
                    reader.read_line(&mut first).unwrap();
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).unwrap();
                        if line.trim().is_empty() {
                            break;
                        }
                        let lower = line.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("range: bytes=") {
                            range = v.trim().trim_end_matches('-').parse::<u64>().ok();
                        }
                    }
                    (first, range)
                };
                if first.contains("/redirect") {
                    let head =
                        "HTTP/1.1 302 Found\r\nLocation: /file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    stream.write_all(head.as_bytes()).unwrap();
                } else {
                    ranges.push(range);
                    let from = range.unwrap_or(0) as usize;
                    let mut out = if range.is_some() {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nConnection: close\r\n\r\n",
                            DATA.len() - from,
                            DATA.len() - 1,
                            DATA.len()
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            DATA.len()
                        )
                    }
                    .into_bytes();
                    let end = if range.is_none() { 20 } else { DATA.len() };
                    out.extend_from_slice(&DATA[from..end]);
                    stream.write_all(&out).unwrap();
                }
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Write);
                let _ = io::copy(&mut stream, &mut io::sink());
            }
            ranges
        });
        (base, handle)
    }

    #[test]
    fn resumes_through_a_redirect_over_real_http() {
        let (base, server) = serve();
        let dir = std::env::temp_dir().join(format!("echo-http-dl-{}", std::process::id()));
        // A failed run leaves its files behind, and Windows reuses process ids.
        let _ = std::fs::remove_dir_all(&dir);
        let asset = Asset {
            url: format!("{base}/redirect"),
            file: "model.bin".into(),
            bytes: DATA.len() as u64,
            sha256: Box::leak(echo_core::update::sha256::hash_hex(DATA).into_boxed_str()),
        };
        let transport = HttpTransport::new(CancelToken::new());
        let run = || download(&asset, &dir, &transport, &|| false, &mut |_, _, _| {});
        assert!(run().is_err());
        let path = run().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), DATA);
        assert_eq!(server.join().unwrap(), [None, Some(20)]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
