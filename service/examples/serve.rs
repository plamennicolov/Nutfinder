//! For developers: the service and the page of the app at http://127.0.0.1:8899, without the window.
//!
//!     cargo run --example serve -- settings.json [port] [CAD files to show in a window of their own]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;

use nutfinder_service::{Options, Request, Service, Viewer};

fn page(root: &Path, path: &str) -> Option<(&'static str, Vec<u8>)> {
    let name = path.split('?').next()?.trim_start_matches('/');
    let name = if name.is_empty() { "index.html" } else { name };
    let kind = match name.rsplit('.').next()? {
        "html" => "text/html",
        "js" => "text/javascript",
        "css" => "text/css",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        _ => return None,
    };
    let inside = !name.split('/').any(|part| part == "..");
    std::fs::read(root.join("app/src").join(name)).ok().filter(|_| inside).map(|data| (kind, data))
}

fn answer(service: &Arc<Service>, viewer: &Viewer, root: &Path, stream: TcpStream) -> std::io::Result<()> {
    let mut input = BufReader::new(&stream);
    let mut line = String::new();
    input.read_line(&mut line)?;
    let (mut length, mut head) = (0, String::new());
    while input.read_line(&mut head)? > 2 {
        if let Some((name, value)) = head.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
            length = value.trim().parse().unwrap_or_else(|_| panic!("{name} is no number"));
        }
        head.clear();
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    let mut parts = line.split(' ');
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let (status, kind, body) = match page(root, path) {
        Some((kind, data)) => (200, kind, data),
        None => {
            let r = match path.strip_prefix("/view") {
                Some(path) => viewer.answer(&Request { method, path, body: &body }),
                None => service.answer(&Request { method, path, body: &body }),
            };
            (r.status, r.kind, r.body)
        }
    };
    write!(&stream, "HTTP/1.1 {status} -\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len())?;
    (&stream).write_all(&body)
}

fn main() {
    let mut given = std::env::args().skip(1);
    let config = given.next().expect("the settings file is missing");
    let port = given.next().map_or(8899, |p| p.parse().expect("the port is no number"));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let viewer = Arc::new(Viewer::new(root, config.clone().into(), std::env::temp_dir().join(format!("nutfinder-viewer-{port}"))));
    let files: Vec<_> = given.map(|file| (viewer.open(Path::new(&file)).0, file)).collect();
    let service = Service::new(Options {
        root: root.into(), config: config.into(), version: "0.0.0".into(), workers: None,
    }).expect("the service cannot start");
    service.start();
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("the port is in use");
    println!("http://{}", listener.local_addr().unwrap());
    for (id, file) in files {
        println!("http://{}/?view={id} {file}", listener.local_addr().unwrap());
    }
    for stream in listener.incoming().flatten() {
        let (service, viewer) = (service.clone(), viewer.clone());
        std::thread::spawn(move || answer(&service, &viewer, root, stream));
    }
}
