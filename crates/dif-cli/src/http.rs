//! Bounded GETs of release files from GitHub, shared by the update check and
//! `upgrade`. A request says nothing but the tool's version.

use std::time::Duration;

use crate::App;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GetError {
    /// No response: DNS, connection, TLS, or a refused redirect.
    Request,
    /// The whole GET, reading included, took longer than its `timeout`.
    TimedOut,
    Status(u16),
    TooLarge,
    Interrupted,
}

/// GETs `url`, following GitHub's redirect to its asset host, within
/// `timeout` overall and reading at most `max_bytes`; `None` when the server
/// answers 404. Only a debug build's local test origin passes
/// `https_only: false`, and it is asked directly: through a proxy the request
/// would leave the machine.
pub fn get(
    app: &App,
    url: &str,
    https_only: bool,
    timeout: Duration,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, GetError> {
    // The operating system's trust store, so a network that inspects TLS works
    // once its certificate is trusted there.
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let agent = ureq::Agent::config_builder()
        // The environment's, or on Windows the system's.
        .proxy(if https_only { ureq::Proxy::try_from_env() } else { None })
        .user_agent(format!("{}/{}", app.name, app.version))
        // Never follow a redirect off TLS.
        .https_only(https_only)
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .tls_config(tls)
        .build()
        .new_agent();
    let mut response = agent.get(url).call().map_err(|error| match error {
        ureq::Error::Timeout(_) => GetError::TimedOut,
        _ => GetError::Request,
    })?;
    match response.status().as_u16() {
        404 => Ok(None),
        200..=299 => {
            response.body_mut().with_config().limit(max_bytes).read_to_vec().map(Some).map_err(|error| match error {
                ureq::Error::BodyExceedsLimit(_) => GetError::TooLarge,
                ureq::Error::Timeout(_) => GetError::TimedOut,
                _ => GetError::Interrupted,
            })
        }
        status => Err(GetError::Status(status)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::time::Duration;

    use super::{GetError, get};

    /// A server that sends `start` and then nothing, holding the connection
    /// open until the client gives up.
    fn stalled(start: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.write_all(start.as_bytes());
            let _ = stream.read_to_end(&mut Vec::new());
        });
        format!("http://{address}/")
    }

    #[test]
    fn a_timeout_is_told_apart_before_and_during_the_body() {
        for start in ["", "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhalf"] {
            let result = get(&crate::TEST, &stalled(start), false, Duration::from_millis(300), 1_000);
            assert_eq!(result, Err(GetError::TimedOut), "{start:?}");
        }
    }
}
