use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut port = None;
    let mut api_key = None;
    let mut model = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => port = args.next().and_then(|value| value.parse::<u16>().ok()),
            "--api-key" => api_key = args.next(),
            "-m" => model = args.next(),
            _ => {}
        }
    }
    let port = port.ok_or_else(|| io::Error::other("Missing --port"))?;
    let api_key = api_key.ok_or_else(|| io::Error::other("Missing --api-key"))?;
    if std::env::var("FAKE_CRASH").as_deref() == Ok("1") {
        if let Some(model) = model {
            std::fs::write(model, port.to_string())?;
        }
        eprintln!("fake crash");
        std::process::exit(3);
    }
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let ignore_health = std::env::var("FAKE_IGNORE_HEALTH").as_deref() == Ok("1");
    let authorization = format!("Bearer {api_key}");
    for mut stream in listener.incoming().flatten() {
        if !ignore_health {
            let _ = handle(&mut stream, &authorization);
        }
    }
    Ok(())
}

fn handle(stream: &mut TcpStream, authorization: &str) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let is_health = line.starts_with("GET /health ");
    let mut authorized = false;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            authorized |=
                name.eq_ignore_ascii_case("authorization") && value.trim() == authorization;
        }
    }
    let status = match (is_health, authorized) {
        (true, true) => "200 OK",
        (true, false) => "401 Unauthorized",
        _ => "404 Not Found",
    };
    write!(
        reader.get_mut(),
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )?;
    // Let the client close first so the server port can be rebound immediately.
    line.clear();
    let _ = reader.read_line(&mut line);
    Ok(())
}
