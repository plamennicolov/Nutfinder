//! Requests to the internet: only for updates of the app and for the search models, when their owner wants them.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use ureq::http::Response;
use ureq::tls::TlsConfig;
#[cfg(windows)]
use ureq::tls::{RootCerts, TlsProvider};
use ureq::{Agent, Body};

use crate::error::{Error, Result};

const BLOCK: usize = 1 << 20;

/// Why a request had no success
#[derive(Debug)]
pub enum Failure {
    /// The number that the server answered with
    Status(u16),
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Status(code) => write!(f, "the server answered {code}"),
            Self::Other(text) => write!(f, "{text}"),
        }
    }
}

pub type Answer = Response<Body>;

/// Windows' own encryption and its own certificates, which include those of a virus scanner or a company's network.
/// ureq must be told: otherwise it looks for rustls, which is not part of the Windows program, and every request fails
#[cfg(windows)]
fn encryption() -> TlsConfig {
    TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build()
}

#[cfg(not(windows))]
fn encryption() -> TlsConfig {
    TlsConfig::default()
}

/// `longest`: the time for everything that arrives, so that a connection without an end cannot block for ever
pub fn get(url: &str, headers: &[(&str, &str)], longest: Duration) -> Result<Answer, Failure> {
    let agent: Agent = Agent::config_builder()
        .user_agent("Nutfinder")
        .tls_config(encryption())
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(longest))
        .build().into();
    let request = headers.iter().fold(agent.get(url), |r, (name, value)| r.header(*name, *value));
    request.call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => Failure::Status(code),
        e => Failure::Other(e.to_string()),
    })
}

/// Write what arrives at the end of a file. Stops as soon as nobody wants it any more
pub fn save(answer: Answer, file: &mut std::fs::File, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let mut from = answer.into_body().into_reader();
    let mut block = vec![0; BLOCK];
    loop {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        match from.read(&mut block)? {
            0 => return Ok(()),
            n => file.write_all(&block[..n])?,
        }
    }
}

/// The SHA-256 of a file, in hexadecimal digits
pub fn digest(path: &Path) -> std::io::Result<String> {
    use sha2::Digest;

    let mut file = std::fs::File::open(path)?;
    let (mut sum, mut block) = (sha2::Sha256::new(), vec![0; BLOCK]);
    loop {
        match file.read(&mut block)? {
            0 => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => sum.update(&block[..n]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the right settings, nothing is sent at all
    #[test]
    fn a_secure_connection_is_begun() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/", server.local_addr().unwrap());
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut first = [0];
            let (mut client, _) = server.accept().unwrap();
            client.read_exact(&mut first).unwrap();
            tell.send(first[0]).unwrap();
        });
        let failure = get(&url, &[], Duration::from_secs(5)).unwrap_err();
        let first = told.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("nothing was sent: {failure}"));
        assert_eq!(first, 22, "a handshake of TLS begins with this number");
    }

    #[test]
    #[ignore = "asks GitHub on the internet"]
    fn github_answers() {
        match get("https://api.github.com/zen", &[], Duration::from_secs(20)) {
            Ok(_) | Err(Failure::Status(_)) => {}
            Err(e) => panic!("{e}"),
        }
    }
}
