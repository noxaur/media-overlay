//! Authorization Code with PKCE for a desktop public client. No client secret.
use super::Result;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use tiny_http::{Header, Response, Server};
use ureq::Agent;

const ADDRESS: &str = "127.0.0.1:43821";
const REDIRECT: &str = "http://127.0.0.1:43821/callback";
const TOKEN: &str = "https://accounts.spotify.com/api/token";

fn nonce() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot generate Spotify sign-in challenge")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn authorization_url(client: &str, verifier: &str, state: &str) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("response_type", "code")
        .append_pair("client_id", client)
        .append_pair("redirect_uri", REDIRECT)
        .append_pair("state", state)
        .append_pair("scope", "user-read-currently-playing user-library-read user-library-modify")
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)))
        .finish();
    format!("https://accounts.spotify.com/authorize?{query}")
}

fn parameter(query: &str, name: &str) -> Option<String> {
    form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

fn authenticate(http: &Agent, file: &Path, known: Option<&str>) -> Result<String> {
    authorize(http, file, known, Server::http(ADDRESS)?, TOKEN, |url| {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let mut browser = Command::new(opener).arg(url).spawn()?;
        std::thread::spawn(move || {
            let _ = browser.wait();
        });
        Ok(())
    })
}

fn authorize(
    http: &Agent,
    file: &Path,
    known: Option<&str>,
    server: Server,
    endpoint: &str,
    open: impl FnOnce(String) -> Result<()>,
) -> Result<String> {
    let (state, verifier) = (nonce()?, nonce()?);
    let setup = format!("/setup/{}", nonce()?);
    let mut client = known.map(str::to_owned);
    let url = match &client {
        Some(id) => authorization_url(id, &verifier, &state),
        None => format!("http://{}{setup}", server.server_addr()),
    };
    open(url)?;
    let deadline = Instant::now() + Duration::from_secs(600);
    while let Some(request) = server.recv_timeout(deadline.saturating_duration_since(Instant::now()))? {
        let (path, query) = request.url().split_once('?').unwrap_or((request.url(), ""));
        let reply = |text: &str| {
            Response::from_string(text)
                .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
                .with_header(Header::from_bytes("Referrer-Policy", "no-referrer").unwrap())
        };
        if path == setup && client.is_none() {
            if let Some(id) =
                parameter(query, "client").filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                let location = authorization_url(&id, &verifier, &state);
                client = Some(id);
                request.respond(
                    reply("")
                        .with_status_code(303)
                        .with_header(Header::from_bytes("Location", location).unwrap()),
                )?;
            } else {
                request.respond(
                    reply(include_str!("setup.html"))
                        .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap()),
                )?;
            }
            continue;
        }
        if path != "/callback" || parameter(query, "state").as_ref() != Some(&state) || client.is_none() {
            request.respond(Response::empty(404))?;
            continue;
        }
        let Some(code) = parameter(query, "code") else {
            request.respond(reply("Spotify access declined. You can close this tab."))?;
            return Err("Access declined".into());
        };
        let id = client.as_deref().unwrap();
        let token = exchange(
            http,
            endpoint,
            file,
            id,
            None,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", REDIRECT),
                ("client_id", id),
                ("code_verifier", &verifier),
            ],
        );
        let _ = request.respond(reply(if token.is_ok() {
            "Spotify connected. Return to Media Overlay to see the result on the heart."
        } else {
            "Could not connect Spotify. Check your app settings and click the heart again."
        }));
        return token;
    }
    Err("Spotify sign-in timed out".into())
}

fn exchange(
    http: &Agent,
    endpoint: &str,
    file: &Path,
    id: &str,
    old: Option<&str>,
    form: &[(&str, &str)],
) -> Result<String> {
    let json: Value = http.post(endpoint).send_form(form.iter().copied())?.body_mut().read_json()?;
    let access = json["access_token"].as_str().ok_or("Missing Spotify access token")?;
    let refresh = json["refresh_token"]
        .as_str()
        .or(old)
        .ok_or("Missing Spotify refresh token")?;
    if Some(refresh) != old {
        let dir = file.parent().unwrap();
        fs::create_dir_all(dir)?;
        // Owner-only temporary file and an atomic rename, including on token rotation.
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        write!(temp, "{}", json!({"client_id": id, "refresh_token": refresh}))?;
        temp.persist(file)?;
    }
    Ok(access.to_owned())
}

pub fn access_token(http: &Agent) -> Result<String> {
    let home = std::env::var_os("HOME").ok_or("Missing home directory")?;
    let file = Path::new(&home).join(".config/media-overlay/spotify.json");
    let stored: Value = match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(e) => return Err(e.into()),
    };
    let configured = std::env::var("MO_SPOTIFY_CLIENT_ID")
        .ok()
        .or_else(|| option_env!("MO_SPOTIFY_CLIENT_ID").map(str::to_owned));
    let saved = stored["client_id"].as_str();
    let id = configured.as_deref().or(saved);
    if let (Some(id), Some(refresh)) = (id, stored["refresh_token"].as_str()) {
        if Some(id) == saved {
            let result = exchange(
                http,
                TOKEN,
                &file,
                id,
                Some(refresh),
                &[("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", id)],
            );
            match result {
                Err(e) if matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::StatusCode(400 | 401))) => {}
                other => return other,
            }
        }
    }
    authenticate(http, &file, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn setup_and_callback_validate_state_before_exchanging_the_code() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("spotify.json");
        let server = Server::http("127.0.0.1:0").unwrap();
        let callback = format!("http://{}/callback", server.server_addr());
        let tokens = Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/token", tokens.server_addr());
        let (send, recv) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            authorize(&Agent::new_with_defaults(), &file, None, server, &endpoint, |url| {
                send.send(url)?;
                Ok(())
            })
            .unwrap()
        });
        let http = Agent::config_builder().max_redirects(0).build().new_agent();
        let setup = recv.recv_timeout(Duration::from_secs(3)).unwrap();
        let page = http.get(&setup).call().unwrap().body_mut().read_to_string().unwrap();
        assert!(page.contains(REDIRECT));
        let redirect = http
            .get(&setup)
            .query("client", "0123456789abcdef0123456789abcdef")
            .call()
            .unwrap();
        assert_eq!(redirect.status(), 303);
        let location = redirect.headers()["location"].to_str().unwrap();
        let query = location.split_once('?').unwrap().1;
        let state = parameter(query, "state").unwrap();
        let challenge = parameter(query, "code_challenge").unwrap();
        assert!(matches!(
            http.get(&callback).query("state", "wrong").query("code", "wrong").call(),
            Err(ureq::Error::StatusCode(404))
        ));
        let browser = std::thread::spawn(move || {
            http.get(callback)
                .query("state", state)
                .query("code", "test-code")
                .call()
                .unwrap()
        });
        let mut request = tokens.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
        let mut form = String::new();
        request.as_reader().read_to_string(&mut form).unwrap();
        assert_eq!(parameter(&form, "code").unwrap(), "test-code");
        assert_eq!(parameter(&form, "redirect_uri").unwrap(), REDIRECT);
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(parameter(&form, "code_verifier").unwrap())),
            challenge
        );
        request
            .respond(Response::from_string(
                r#"{"access_token":"access","refresh_token":"refresh"}"#,
            ))
            .unwrap();
        assert_eq!(browser.join().unwrap().status(), 200);
        assert_eq!(worker.join().unwrap(), "access");
    }

    #[test]
    fn authorization_uses_the_rfc7636_challenge_and_registered_callback() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let url = authorization_url("client", verifier, "nonce");
        assert!(!url.contains(verifier));
        let query = url.split_once('?').unwrap().1;
        assert_eq!(
            parameter(query, "code_challenge").unwrap(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(parameter(query, "state").unwrap(), "nonce");
        assert_eq!(parameter(query, "redirect_uri").unwrap(), REDIRECT);
        assert!(include_str!("setup.html").contains(REDIRECT));
    }

    #[test]
    fn refresh_preserves_or_replaces_the_private_token_without_storing_access_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("spotify.json");
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/token", server.server_addr());
        let worker = std::thread::spawn(move || {
            for body in [
                r#"{"access_token":"a","refresh_token":"one"}"#,
                r#"{"access_token":"b"}"#,
                r#"{"access_token":"c","refresh_token":"two"}"#,
            ] {
                let request = server.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
                assert_eq!(request.method().as_str(), "POST");
                request.respond(Response::from_string(body)).unwrap();
            }
        });
        let http = Agent::new_with_defaults();
        for (old, access, refresh) in [(None, "a", "one"), (Some("one"), "b", "one"), (Some("one"), "c", "two")] {
            assert_eq!(
                exchange(&http, &url, &file, "id", old, &[("client_id", "id")]).unwrap(),
                access
            );
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
            let stored: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(stored, json!({"client_id":"id", "refresh_token":refresh}));
        }
        worker.join().unwrap();
    }
}
