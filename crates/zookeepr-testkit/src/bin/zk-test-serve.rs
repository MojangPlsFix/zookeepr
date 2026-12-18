//! `zk-test-serve <port-file>`: the busy dev server of the Windows matrix (M5.X3). It listens on `127.0.0.1` at an
//! OS-chosen port, publishes the port number in `<port-file>` (written whole, then renamed into place) and answers
//! every connection with `200 ok`, until it is killed. Like `npx http-server` it keeps its working directory where it
//! was started, so on Windows it holds a handle on that directory while it runs.

use std::io::{Read, Write};
use std::net::TcpListener;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(port_file), None) = (args.next(), args.next()) else {
        eprintln!("usage: zk-test-serve <port-file>");
        std::process::exit(2);
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap_or_else(|err| {
        eprintln!("zk-test-serve: bind: {err}");
        std::process::exit(2);
    });
    let port = listener.local_addr().map_or(0, |a| a.port());
    let tmp = format!("{port_file}.tmp");
    if let Err(err) = std::fs::write(&tmp, port.to_string()).and_then(|()| std::fs::rename(&tmp, &port_file)) {
        eprintln!("zk-test-serve: {port_file}: {err}");
        std::process::exit(2);
    }
    for stream in listener.incoming().flatten() {
        let mut stream = stream;
        let mut request = [0u8; 512];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
    }
}
