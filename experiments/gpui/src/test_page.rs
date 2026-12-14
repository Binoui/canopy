use std::{
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

pub fn serve(html: &'static [u8]) -> io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let site = format!("http://{}", listener.local_addr()?);
    thread::spawn(move || {
        // Chromium may open and abandon a speculative connection before sending the GET.
        for mut client in listener.incoming().flatten() {
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut lines = BufReader::new(&client).lines();
            if !matches!(lines.next(), Some(Ok(line)) if line.starts_with("GET / ")) {
                continue;
            }
            if lines.any(|line| line.is_ok_and(|s| s.is_empty())) {
                write!(client, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", html.len()).unwrap();
                client.write_all(html).unwrap();
                break;
            }
        }
    });
    Ok(site)
}
