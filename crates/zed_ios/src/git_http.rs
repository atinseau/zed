//! Stateless Git smart HTTP over the same TLS stack as the mobile marketplace.
//! libgit2 performs pack negotiation, validation and object storage.
use super::*;
use git2::transport::{Service, SmartSubtransport, SmartSubtransportStream, Transport};
use reqwest::blocking::Client;
use std::{
    cell::RefCell,
    io::{self, Read, Write},
    time::Duration,
};

const MAX: usize = 64 * 1024 * 1024;
const ENDPOINT: &str = "duogit://session/repository";

struct Session {
    base: String,
    client: Client,
    credentials: Option<(String, String)>,
}
thread_local! {static SESSION:RefCell<Option<Session>>=const{RefCell::new(None)};}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        SESSION.with(|s| s.take());
    }
}

pub fn register() -> Result<()> {
    // SAFETY: called once by main before starting any worker or Git operation.
    unsafe {
        git2::transport::register("duogit", |remote| Transport::smart(remote, true, Http))?;
    }
    Ok(())
}

pub(crate) fn check(raw: &str) -> Result<()> {
    ensure!(
        raw.len() <= 1024
            && raw.is_ascii()
            && raw.starts_with("https://")
            && !raw
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            && !raw.contains(['@', '\\', '?', '#']),
        "Utilisez une URL HTTPS sans identifiants ni paramètres"
    );
    let url = url::Url::parse(raw).context("Adresse Git invalide")?;
    ensure!(
        url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().trim_matches('/').len() > 0
            && url.as_str() == raw,
        "Adresse HTTPS non canonique"
    );
    Ok(())
}

pub(super) fn with_remote<T>(
    repo: &Repository,
    url: &str,
    auth: &str,
    f: impl FnOnce(&mut git2::Remote<'_>) -> Result<T>,
) -> Result<T> {
    check(url)?;
    #[allow(unused_mut)]
    let mut client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .user_agent("git/2.48 (Zed Duo)");
    // The test runner creates a new ephemeral CA for its loopback Git fixture.
    #[cfg(any(target_env = "sim", target_os = "macos"))]
    if url.starts_with("https://127.0.0.1:")
        && let Ok(cert) = std::env::var("ZED_DUO_TEST_CERT")
    {
        client = client.add_root_certificate(reqwest::Certificate::from_pem(cert.as_bytes())?);
    }
    let credentials = if auth.is_empty() {
        None
    } else {
        let (user, secret) = auth.split_once(':').context("Utilisez identifiant:jeton")?;
        ensure!(
            !user.is_empty()
                && !secret.is_empty()
                && auth.len() <= 4096
                && !auth.chars().any(char::is_control),
            "Identifiant ou jeton invalide"
        );
        Some((user.to_owned(), secret.to_owned()))
    };
    let session = Session {
        base: url.trim_end_matches('/').to_owned(),
        client: client.build()?,
        credentials,
    };
    let mut remote = repo.remote_anonymous(ENDPOINT)?;
    ensure!(
        remote.url()? == ENDPOINT && remote.pushurl()?.is_none(),
        "Réécriture de transport refusée"
    );
    ensure!(
        SESSION.with(|s| s.borrow().is_none()),
        "Transfert déjà en cours"
    );
    SESSION.with(|s| *s.borrow_mut() = Some(session));
    let _guard = Guard;
    f(&mut remote)
}

struct Http;
impl SmartSubtransport for Http {
    fn action(
        &self,
        url: &str,
        service: Service,
    ) -> Result<Box<dyn SmartSubtransportStream>, git2::Error> {
        if url != ENDPOINT {
            return Err(git2::Error::from_str("Destination Git inattendue"));
        }
        Ok(Box::new(Stream {
            service,
            request: vec![],
            response: None,
            count: 0,
        }))
    }
    fn close(&self) -> Result<(), git2::Error> {
        Ok(())
    }
}
struct Stream {
    service: Service,
    request: Vec<u8>,
    response: Option<Box<dyn Read + Send>>,
    count: usize,
}
impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.response.is_some() || bytes.len() > MAX - self.request.len() {
            return Err(io::Error::other("Envoi Git trop volumineux"));
        }
        self.request.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Stream {
    fn send(&mut self, s: &Session) -> io::Result<Box<dyn Read + Send>> {
        use Service::*;
        let rpc = match self.service {
            UploadPackLs | UploadPack => "git-upload-pack",
            ReceivePackLs | ReceivePack => "git-receive-pack",
        };
        let (mut req, content) = if matches!(self.service, UploadPackLs | ReceivePackLs) {
            (
                s.client.get(format!("{}/info/refs?service={rpc}", s.base)),
                format!("application/x-{rpc}-advertisement"),
            )
        } else {
            (
                s.client
                    .post(format!("{}/{rpc}", s.base))
                    .header("Content-Type", format!("application/x-{rpc}-request"))
                    .body(std::mem::take(&mut self.request)),
                format!("application/x-{rpc}-result"),
            )
        };
        if let Some((user, password)) = &s.credentials {
            req = req.basic_auth(user, Some(password));
        }
        let response = req
            .header("Accept", &content)
            .send()
            .map_err(|_| io::Error::other("Connexion Git HTTPS impossible"))?;
        if response.status() != 200 {
            return Err(io::Error::other(format!(
                "Git HTTP {}",
                response.status().as_u16()
            )));
        }
        if response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(';').next())
            != Some(content.as_str())
        {
            return Err(io::Error::other("Réponse Git HTTP inattendue"));
        }
        // RemoteHead::name expects UTF-8. Reject malformed advertisements
        // before libgit2 makes those names available to the branch picker.
        if matches!(self.service, UploadPackLs | ReceivePackLs) {
            let mut data = Vec::new();
            response.take(4 * 1024 * 1024 + 1).read_to_end(&mut data)?;
            if data.len() > 4 * 1024 * 1024 || std::str::from_utf8(&data).is_err() {
                return Err(io::Error::other("Annonce Git invalide"));
            }
            return Ok(Box::new(io::Cursor::new(data)));
        }
        Ok(Box::new(response))
    }
}
impl Read for Stream {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.response.is_none() {
            self.response = Some(SESSION.with(|s| {
                self.send(
                    s.borrow()
                        .as_ref()
                        .ok_or_else(|| io::Error::other("Session absente"))?,
                )
            })?);
        }
        if self.count > MAX {
            return Err(io::Error::other("Réponse trop longue"));
        }
        let len = bytes.len().min(MAX + 1 - self.count);
        let n = self.response.as_mut().unwrap().read(&mut bytes[..len])?;
        self.count += n;
        if self.count > MAX {
            return Err(io::Error::other("Réponse Git trop volumineuse"));
        }
        Ok(n)
    }
}
