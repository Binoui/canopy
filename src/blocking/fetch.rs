use std::{io::Read, sync::Arc, time::Duration};

use anyhow::{bail, Context, Result};
use url::Url;

use super::lists::{self, MAX_LIST_BYTES};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

fn build_agent() -> ureq::Agent {
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build()
        .into()
}

pub fn fetch_list(url: &Url) -> Result<Vec<u8>> {
    fetch_list_with_limit(url, MAX_LIST_BYTES)
}

fn fetch_list_with_limit(initial: &Url, max_bytes: usize) -> Result<Vec<u8>> {
    let agent = build_agent();
    let mut current = initial.clone();
    let mut redirects = 0;

    loop {
        let response = agent
            .get(current.as_str())
            .call()
            .context("Could not fetch the list")?;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);

        match lists::next_hop(&current, status, location.as_deref(), redirects)
            .context("Could not fetch the list")?
        {
            Some(next) => {
                redirects += 1;
                current = next;
                continue;
            }
            None => {
                if let Some(len) = response
                    .headers()
                    .get("content-length")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|raw| raw.trim().parse::<u64>().ok())
                {
                    if len > max_bytes as u64 {
                        bail!("The list is larger than the size limit.");
                    }
                }
                let mut reader = response
                    .into_body()
                    .into_reader()
                    .take((max_bytes as u64).saturating_add(1));
                let mut body = Vec::new();
                reader
                    .read_to_end(&mut body)
                    .context("Could not read the list response")?;
                if body.len() > max_bytes {
                    bail!("The list is larger than the size limit.");
                }
                return Ok(body);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{SocketAddr, TcpListener},
        thread,
    };

    use crate::address::web_url;

    use super::*;

    fn serve<F>(count: usize, handler: F) -> (SocketAddr, thread::JoinHandle<()>)
    where
        F: Fn(&str) -> Vec<u8> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..count {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                let _ = reader.read_line(&mut request_line);
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let path = request_line.split_whitespace().nth(1).unwrap_or("/");
                let response = handler(path);
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        (addr, handle)
    }

    #[test]
    fn follows_up_to_three_redirects_and_rejects_fourth() {
        let (addr, handle) = serve(4, |path| match path {
            "/hop0" => {
                b"HTTP/1.1 302 Found\r\nLocation: /hop1\r\nContent-Length: 0\r\n\r\n".to_vec()
            }
            "/hop1" => {
                b"HTTP/1.1 301 Moved\r\nLocation: /hop2\r\nContent-Length: 0\r\n\r\n".to_vec()
            }
            "/hop2" => {
                b"HTTP/1.1 307 Temp\r\nLocation: /final.txt\r\nContent-Length: 0\r\n\r\n".to_vec()
            }
            _ => b"HTTP/1.1 200 OK\r\nContent-Length: 26\r\n\r\n[Adblock Plus 2.0]\n||a.t^\n"
                .to_vec(),
        });
        let url = web_url(&format!("http://{addr}/hop0")).unwrap();
        let body = fetch_list(&url).unwrap();
        assert_eq!(body, b"[Adblock Plus 2.0]\n||a.t^\n");
        handle.join().unwrap();

        let (addr, handle) = serve(4, |path| match path {
            "/r0" => b"HTTP/1.1 302 Found\r\nLocation: /r1\r\nContent-Length: 0\r\n\r\n".to_vec(),
            "/r1" => b"HTTP/1.1 302 Found\r\nLocation: /r2\r\nContent-Length: 0\r\n\r\n".to_vec(),
            "/r2" => b"HTTP/1.1 302 Found\r\nLocation: /r3\r\nContent-Length: 0\r\n\r\n".to_vec(),
            _ => b"HTTP/1.1 302 Found\r\nLocation: /r4\r\nContent-Length: 0\r\n\r\n".to_vec(),
        });
        let url = web_url(&format!("http://{addr}/r0")).unwrap();
        assert!(fetch_list(&url).is_err());
        handle.join().unwrap();
    }

    #[test]
    fn reads_chunked_response_and_enforces_size_cap() {
        let chunk = "[Adblock Plus 2.0]\n||chunk.test^\n";
        let encoded = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            chunk.len(),
            chunk
        );
        let (addr, handle) = serve(1, move |_| encoded.clone().into_bytes());
        let url = web_url(&format!("http://{addr}/chunked.txt")).unwrap();
        let body = fetch_list(&url).unwrap();
        assert_eq!(body, chunk.as_bytes());
        handle.join().unwrap();

        let oversize_chunk = vec![b'a'; 65];
        let mut oversize = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
            oversize_chunk.len()
        )
        .into_bytes();
        oversize.extend_from_slice(&oversize_chunk);
        oversize.extend_from_slice(b"\r\n0\r\n\r\n");

        let (addr, handle) = serve(1, move |_| oversize.clone());
        let url = web_url(&format!("http://{addr}/big-chunked.txt")).unwrap();
        assert!(fetch_list_with_limit(&url, 64).is_err());
        handle.join().unwrap();
    }

    #[test]
    fn rejects_unsupported_redirect_and_http_error() {
        let (addr, handle) = serve(1, |_| {
            b"HTTP/1.1 302 Found\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\n\r\n"
                .to_vec()
        });
        let url = web_url(&format!("http://{addr}/bad-redirect")).unwrap();
        assert!(fetch_list(&url).is_err());
        handle.join().unwrap();

        let (addr, handle) = serve(1, |_| {
            b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n".to_vec()
        });
        let url = web_url(&format!("http://{addr}/err")).unwrap();
        assert!(fetch_list(&url).is_err());
        handle.join().unwrap();
    }

    #[test]
    fn enforces_sixteen_mib_cap() {
        let too_large = MAX_LIST_BYTES + 1;
        let header = format!("HTTP/1.1 200 OK\r\nContent-Length: {too_large}\r\n\r\n");
        let (addr, handle) = serve(1, move |_| header.clone().into_bytes());
        let url = web_url(&format!("http://{addr}/huge.txt")).unwrap();
        assert!(fetch_list(&url).is_err());
        handle.join().unwrap();
    }
}
