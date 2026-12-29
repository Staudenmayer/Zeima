//! One place for how the app makes TLS connections, so that every request and the sync WebSocket trust
//! the same certificates.
//!
//! On Android that is the system's verifier: public CAs and the ones the person installed on the device (a
//! self-hosted server's private CA). ureq's bundled roots would not know the latter, and the WebSocket's
//! native-roots loader finds no certificates there at all. Elsewhere the libraries' defaults are used.

//!
//! A phone's release build speaks TLS only, also after a redirect, and a phone never follows a redirect of a
//! request that carries the access token.

use std::time::Duration;

use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::handshake::client::{Request, Response};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// What differs between a phone and a desktop.
#[derive(Clone, Copy)]
struct Policy {
    https_only: bool,
    bearer_redirects: bool,
}

fn policy() -> Policy {
    let (phone, plain_http) = (cfg!(mobile), crate::account::plain_http_allowed());
    // Tests run the callers of this module as a phone would.
    #[cfg(test)]
    let (phone, plain_http) = tests::AS_PHONE.get().map_or((phone, plain_http), |p| (true, p));
    Policy {
        https_only: phone && !plain_http,
        bearer_redirects: !phone,
    }
}

/// The settings every agent starts from. A status is an answer, not an error.
pub(crate) fn config(timeout: Duration) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    let builder = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .https_only(policy().https_only)
        .timeout_global(Some(timeout));
    #[cfg(target_os = "android")]
    let builder = builder.tls_config(
        ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build(),
    );
    builder
}

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    config(timeout).build().into()
}

/// For requests with the access token. On a phone a redirect is the answer (the API sends none).
pub(crate) fn bearer_agent(timeout: Duration) -> ureq::Agent {
    let builder = config(timeout);
    let builder = if policy().bearer_redirects {
        builder
    } else {
        builder.max_redirects(0)
    };
    builder.build().into()
}

/// Opens a WebSocket (`ws://` or `wss://`). The library follows no redirects.
pub(crate) async fn connect_websocket(
    request: Request,
) -> Result<(WebSocketStream<MaybeTlsStream<TcpStream>>, Response), String> {
    if policy().https_only && request.uri().scheme_str() != Some("wss") {
        return Err("the server address must start with https://".into());
    }
    #[cfg(target_os = "android")]
    {
        let connector = tokio_tungstenite::Connector::Rustls(android::tls_config()?);
        tokio_tungstenite::connect_async_tls_with_config(request, None, false, Some(connector))
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        tokio_tungstenite::connect_async(request)
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "android")]
pub(crate) use android::init_platform_verifier;

#[cfg(target_os = "android")]
mod android {
    use std::sync::Arc;

    use jni::objects::JObject;
    use jni::{jni_sig, jni_str, JavaVM};
    use rustls_platform_verifier::BuilderVerifierExt;

    /// Hands the certificate verifier the app's context. Before this, a TLS connection panics, so it runs
    /// first in `setup`. tao has initialised `ndk-context` by then.
    pub(crate) fn init_platform_verifier() -> Result<(), String> {
        let android = ndk_context::android_context();
        // SAFETY: the pointers are the running VM and a global reference to the context, both set by tao
        // and valid for the life of the process.
        let vm = unsafe { JavaVM::from_raw(android.vm().cast()) };
        vm.attach_current_thread(|env| -> Result<(), jni::errors::Error> {
            // SAFETY: as above; the reference is not deleted through this `JObject`.
            let context = unsafe { JObject::from_raw(env, android.context().cast()) };
            let application = env
                .call_method(
                    &context,
                    jni_str!("getApplicationContext"),
                    jni_sig!("()Landroid/content/Context;"),
                    &[],
                )?
                .l()?;
            rustls_platform_verifier::android::init_with_env(env, application)
        })
        .map_err(|e| format!("certificate verifier: {e}"))
    }

    pub(super) fn tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(BuilderVerifierExt::with_platform_verifier)
            .map_err(|e| format!("TLS: {e}"))?
            .with_no_client_auth();
        Ok(Arc::new(config))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    use super::*;

    thread_local! {
        /// `Some(plain_http_allowed)`: behave like a phone on this thread.
        pub(super) static AS_PHONE: Cell<Option<bool>> = const { Cell::new(None) };
    }

    /// `run` as on a phone: a release build refuses plain http, a debug build allows it.
    pub(crate) fn as_phone<T>(release: bool, run: impl FnOnce() -> T) -> T {
        AS_PHONE.set(Some(!release));
        let result = run();
        AS_PHONE.set(None);
        result
    }

    /// A server that answers every request with `answer` over `serve`, and counts the requests.
    fn stub<S: Read + Write>(
        answer: String,
        serve: impl Fn(std::net::TcpStream) -> S + Send + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = serve(stream.unwrap());
                let mut request = [0; 8192];
                if stream.read(&mut request).is_ok_and(|n| n > 0) {
                    count.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(answer.as_bytes());
                    let _ = stream.flush();
                }
            }
        });
        (address, hits)
    }

    /// A plain http server for this module and the callers of [`bearer_agent`].
    pub(crate) fn plain(answer: String) -> (String, Arc<AtomicUsize>) {
        let (address, hits) = stub(answer, |s| s);
        (format!("http://{address}"), hits)
    }

    pub(crate) fn ok() -> String {
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".into()
    }

    pub(crate) fn redirect(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// For each caller that sends the access token: `succeeds` calls it with an address.
    pub(crate) fn check_bearer_call(succeeds: impl Fn(&str) -> bool) {
        let (target, target_hits) = plain(ok());
        let (server, hits) = plain(redirect(&target));
        assert!(!as_phone(true, || succeeds(&server)));
        assert_eq!(hits.load(Ordering::SeqCst), 0, "the token went out over http");
        assert!(!as_phone(false, || succeeds(&server)));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(target_hits.load(Ordering::SeqCst), 0, "the redirect was followed");
        // The desktop follows, as before.
        assert!(succeeds(&server));
        assert_eq!(target_hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_phone_release_build_is_https_only_and_a_desktop_is_as_before() {
        let settings = || {
            let https_only = agent(Duration::from_secs(1)).config().https_only();
            let redirects = bearer_agent(Duration::from_secs(1)).config().max_redirects();
            (https_only, redirects)
        };
        let default = ureq::config::Config::default().max_redirects();
        assert_eq!(settings(), (false, default));
        assert_eq!(as_phone(true, settings), (true, 0));
        assert_eq!(as_phone(false, settings), (false, 0));
    }

    #[test]
    fn a_phone_release_build_does_not_follow_https_to_http() {
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

        // A certificate for this test run only.
        let certified = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
        let certificate = certified.cert.der().clone();
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der()));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![certificate.clone()], key)
                .unwrap(),
        );
        let (plain, plain_hits) = plain(ok());
        let (address, tls_hits) = stub(redirect(&plain), move |stream| {
            rustls::StreamOwned::new(rustls::ServerConnection::new(server.clone()).unwrap(), stream)
        });
        let get = || {
            let root = ureq::tls::Certificate::from_der(&certificate).to_owned();
            let agent: ureq::Agent = config(Duration::from_secs(5))
                .tls_config(
                    ureq::tls::TlsConfig::builder()
                        .root_certs(ureq::tls::RootCerts::new_with_certs(&[root]))
                        .build(),
                )
                .build()
                .into();
            agent
                .get(format!("https://{address}/"))
                .call()
                .map(|r| r.status().as_u16())
        };
        let refused = as_phone(true, get);
        assert!(
            matches!(refused, Err(ureq::Error::RequireHttpsOnly(_))),
            "{refused:?}"
        );
        assert_eq!(tls_hits.load(Ordering::SeqCst), 1);
        assert_eq!(plain_hits.load(Ordering::SeqCst), 0);
        // The desktop follows, as before.
        assert_eq!(get().unwrap(), 200);
        assert_eq!(plain_hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_phone_websocket_is_tls_only_and_follows_no_redirect() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (target, target_hits) = plain(ok());
        let (server, hits) = plain(redirect(&target.replace("http://", "ws://")));
        let connect = || {
            let request = server.replace("http://", "ws://").into_client_request().unwrap();
            runtime.block_on(connect_websocket(request)).unwrap_err()
        };
        assert!(as_phone(true, connect).contains("https://"));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert!(as_phone(false, connect).contains("302"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(target_hits.load(Ordering::SeqCst), 0);
    }
}
