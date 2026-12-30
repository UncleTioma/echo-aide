//! Manual smoke check: `cargo run -p echo-brain --example get -- https://example.com`
//! Prints status/body size; also used to measure the binary size of one request.

use echo_brain::http::{HttpClient, HttpConfig};

fn main() {
    let url = std::env::args().nth(1).unwrap_or_else(|| "https://example.com/".into());
    let client = HttpClient::new(&HttpConfig::default());
    match client.get_json::<serde_json::Value>(&url, &[]) {
        Ok(v) => println!("json: {} bytes", v.to_string().len()),
        // example.com is HTML: a Protocol error means TLS + HTTP worked.
        Err(e) => println!("{e}"),
    }
}
