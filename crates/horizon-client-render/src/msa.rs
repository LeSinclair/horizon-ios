//! Microsoft account sign-in inside the game, for iPhone and iPad, where no launcher signs in
//! and hands over a session file. The same flow as the launcher's (`launcher/src/account.rs`,
//! docs/microsoft-account.md): the OAuth device code, Xbox Live, XSTS, the Minecraft services,
//! the ownership check and the profile.
//!
//! The account is kept in the app's private Library folder (not Documents, which the Files app
//! shows): the Microsoft refresh token and the last Minecraft token with its expiry. A start
//! reuses the Minecraft token while it has an hour left, else renews it with the refresh token.
//! Tokens never reach logs or errors.
//!
//! The Azure app (client ID) is `HORIZON_MSA_CLIENT_ID` at build time, as for the launcher.
use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use crate::auth::AuthSession;

const SCOPE: &str = "XboxLive.signin offline_access";
const MICROSOFT: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0";
const XBOX_USER: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MINECRAFT: &str = "https://api.minecraftservices.com";
/// The Minecraft token is renewed at start when it has less than this left.
const RENEW_BEFORE: u64 = 3600;

/// The configured Azure app, if any.
pub fn client_id() -> Option<&'static str> {
    option_env!("HORIZON_MSA_CLIENT_ID")
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(&format!("Horizon/{}", horizon_core::release::VERSION))
        .build()
}

/// One request: the status and the JSON body (Null when there is none). Transport errors name
/// the service only.
fn send(
    request: ureq::Request,
    body: Option<Body>,
    service: &str,
) -> Result<(u16, Value), String> {
    let result = match body {
        None => request.call(),
        Some(Body::Form(fields)) => request.send_form(&fields),
        Some(Body::Json(value)) => request
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .send_string(&value.to_string()),
    };
    let response = match result {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(_)) => {
            return Err(format!(
                "Could not reach {service}. Check your internet connection."
            ));
        }
    };
    let status = response.status();
    let text = response.into_string().unwrap_or_default();
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

enum Body<'a> {
    Form(Vec<(&'a str, &'a str)>),
    Json(Value),
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn oauth_error(v: &Value) -> String {
    match v.get("error").and_then(Value::as_str) {
        Some("authorization_declined") => "Sign-in was declined in the browser.".into(),
        Some("expired_token") => "The sign-in code expired. Try again.".into(),
        Some("invalid_grant") => "Your Microsoft sign-in expired. Sign in again.".into(),
        Some("invalid_client" | "unauthorized_client") => {
            "Microsoft refused this build's app registration (client ID).".into()
        }
        Some(other) => format!("Microsoft sign-in failed ({other})."),
        None => "Microsoft sign-in failed.".into(),
    }
}

fn xsts_error(code: u64) -> String {
    match code {
        2148916233 => "This Microsoft account has no Xbox profile yet: sign in once at xbox.com.".into(),
        2148916235 => "Xbox Live is not available in your country or region.".into(),
        2148916236 | 2148916237 => "This account needs adult verification on xbox.com.".into(),
        2148916238 => "A child account: an adult has to add it to a Microsoft family first.".into(),
        other => format!("Xbox Live refused the sign-in (error {other})."),
    }
}

/// The Microsoft tokens (the access token only lasts for the Xbox step).
struct MsTokens {
    access: String,
    refresh: String,
}

fn ms_tokens(status: u16, v: &Value) -> Result<MsTokens, String> {
    match (
        status,
        str_field(v, "access_token"),
        str_field(v, "refresh_token"),
    ) {
        (200, Some(access), Some(refresh)) => Ok(MsTokens { access, refresh }),
        _ => Err(oauth_error(v)),
    }
}

/// What the player types (or the link fills in) at the verification page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub user_code: String,
    pub verification_uri: String,
}

impl Code {
    /// The page to type the code at. Not with the code filled in (`?otc=`): login.live.com
    /// answers that with "The request is not valid".
    pub fn link(&self) -> String {
        self.verification_uri.clone()
    }
}

/// The saved account (the private file's JSON).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Saved {
    refresh_token: String,
    minecraft_token: String,
    minecraft_expires_at: u64,
    name: String,
    /// Without dashes.
    uuid: String,
    #[serde(default)]
    xuid: Option<String>,
}

/// `$HOME/Library/Application Support/horizon-account.json`: the app's own folder, which the
/// Files app doesn't show.
fn saved_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("horizon-account.json"),
    )
}

fn load() -> Option<Saved> {
    let text = std::fs::read_to_string(saved_path()?).ok()?;
    serde_json::from_str(&text).ok()
}

fn save(saved: &Saved) -> Result<(), String> {
    let path = saved_path().ok_or("no home folder")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string(saved).map_err(|e| e.to_string())?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, &path))
        .map_err(|e| e.to_string())
}

/// The saved account's player name, without touching the network (the launcher shows it; the
/// sign-in only keeps accounts that own Minecraft: Java Edition).
pub fn saved_name() -> Option<String> {
    load().map(|s| s.name)
}

/// Forget the saved account.
pub fn sign_out() {
    if let Some(path) = saved_path() {
        let _ = std::fs::remove_file(path);
    }
    *STATE.lock().unwrap() = State::SignedOut;
}

fn session_of(saved: &Saved) -> Option<AuthSession> {
    AuthSession::parse(
        &json!({
            "name": saved.name,
            "uuid": saved.uuid,
            "access_token": saved.minecraft_token,
            "user_type": "msa",
            "xuid": saved.xuid,
        })
        .to_string(),
    )
    .ok()
}

/// The saved account as a session for this run: its Minecraft token while it has an hour left,
/// else a renewed one (network; a short timeout, since this runs as the app starts). `None`
/// without a saved account, offline, or when the sign-in has expired (then the file goes).
pub fn saved_session() -> Option<AuthSession> {
    let mut saved = load()?;
    if saved.minecraft_expires_at > now() + RENEW_BEFORE {
        return session_of(&saved);
    }
    let client = client_id()?;
    let agent = agent(Duration::from_secs(8));
    let renewed = (|| {
        let (status, v) = send(
            agent.post(&format!("{MICROSOFT}/token")),
            Some(Body::Form(vec![
                ("grant_type", "refresh_token"),
                ("client_id", client),
                ("refresh_token", &saved.refresh_token),
                ("scope", SCOPE),
            ])),
            "Microsoft",
        )?;
        if v.get("error").and_then(Value::as_str) == Some("invalid_grant") {
            sign_out();
            return Err("the Microsoft sign-in expired".to_owned());
        }
        let ms = ms_tokens(status, &v)?;
        let mc = minecraft_login(&agent, &ms.access)?;
        Ok::<_, String>((ms.refresh, mc))
    })();
    match renewed {
        Ok((refresh, mc)) => {
            saved.refresh_token = refresh;
            saved.minecraft_token = mc.token;
            saved.minecraft_expires_at = mc.expires_at;
            saved.xuid = mc.xuid.or(saved.xuid);
            if let Err(e) = save(&saved) {
                log::warn!("Horizon: could not save the account: {e}");
            }
            session_of(&saved)
        }
        Err(e) => {
            log::warn!("Horizon: not signed in: {e}");
            None
        }
    }
}

struct Minecraft {
    token: String,
    expires_at: u64,
    xuid: Option<String>,
}

fn minecraft_login(agent: &ureq::Agent, ms_access: &str) -> Result<Minecraft, String> {
    let (status, xbl) = send(
        agent.post(XBOX_USER),
        Some(Body::Json(json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={ms_access}"),
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT",
        }))),
        "Xbox Live",
    )?;
    let xbl_token = str_field(&xbl, "Token")
        .filter(|_| status == 200)
        .ok_or("Xbox Live refused the sign-in.")?;
    let (status, xsts) = send(
        agent.post(XSTS),
        Some(Body::Json(json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl_token] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT",
        }))),
        "Xbox Live",
    )?;
    if let Some(code) = xsts.get("XErr").and_then(Value::as_u64) {
        return Err(xsts_error(code));
    }
    let claims = xsts.pointer("/DisplayClaims/xui/0");
    let (Some(xsts_token), Some(uhs)) = (
        str_field(&xsts, "Token").filter(|_| status == 200),
        claims.and_then(|c| str_field(c, "uhs")),
    ) else {
        return Err("Xbox Live refused the sign-in.".into());
    };
    let xuid = claims.and_then(|c| str_field(c, "xid"));
    let xtoken = format!("XBL3.0 x={uhs};{xsts_token}");
    let lifetime = |v: &Value| v.get("expires_in").and_then(Value::as_u64).unwrap_or(86400);
    // `launcher/login` first (a new account's `login_with_xbox` token names no profile), then
    // `login_with_xbox`, as the launcher does.
    if let Ok((200, v)) = send(
        agent.post(&format!("{MINECRAFT}/launcher/login")),
        Some(Body::Json(
            json!({ "xtoken": xtoken, "platform": "PC_LAUNCHER" }),
        )),
        "the Minecraft services",
    ) && let Some(token) = str_field(&v, "access_token")
    {
        return Ok(Minecraft {
            token,
            expires_at: now() + lifetime(&v),
            xuid,
        });
    }
    let (status, mc) = send(
        agent.post(&format!("{MINECRAFT}/authentication/login_with_xbox")),
        Some(Body::Json(json!({ "identityToken": xtoken }))),
        "the Minecraft services",
    )?;
    match (status, str_field(&mc, "access_token")) {
        (200, Some(token)) => Ok(Minecraft {
            token,
            expires_at: now() + lifetime(&mc),
            xuid,
        }),
        (429, _) => Err("Too many sign-ins in a short time. Wait a minute.".into()),
        _ => Err("The Minecraft services refused the sign-in.".into()),
    }
}

fn bearer(request: ureq::Request, token: &str) -> ureq::Request {
    request.set("Authorization", &format!("Bearer {token}"))
}

fn owns_game(agent: &ureq::Agent, token: &str) -> Result<bool, String> {
    let (status, v) = send(
        bearer(agent.get(&format!("{MINECRAFT}/entitlements/mcstore")), token),
        None,
        "the Minecraft services",
    )?;
    if status != 200 {
        return Err("Could not check which games this account owns.".into());
    }
    Ok(v.get("items")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|i| {
                matches!(
                    i.get("name").and_then(Value::as_str),
                    Some("game_minecraft" | "product_minecraft")
                )
            })
        }))
}

/// The profile's (undashed UUID, name); none when the account has no profile.
fn profile(agent: &ureq::Agent, token: &str) -> Result<Option<(String, String)>, String> {
    let (status, v) = send(
        bearer(agent.get(&format!("{MINECRAFT}/minecraft/profile")), token),
        None,
        "the Minecraft services",
    )?;
    if status == 404 {
        return Ok(None);
    }
    match (str_field(&v, "id"), str_field(&v, "name")) {
        (Some(id), Some(name)) => Ok(Some((id.replace('-', "").to_lowercase(), name))),
        _ => Err("Could not read the Minecraft profile.".into()),
    }
}

/// Where an in-game sign-in is.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    /// Asking Microsoft for a code.
    Starting,
    /// Waiting for the player at the verification page.
    Code(Code),
    /// Xbox Live, the Minecraft services, ownership and the profile.
    Finishing,
    /// Signed in as this name; the next start plays with it.
    Done(String),
    /// The saved account was forgotten.
    SignedOut,
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

pub fn state() -> State {
    STATE.lock().unwrap().clone()
}

/// Start a sign-in on a worker thread, unless one is running.
pub fn start_sign_in() {
    let Some(client) = client_id() else {
        *STATE.lock().unwrap() =
            State::Failed("This build has no Microsoft sign-in (HORIZON_MSA_CLIENT_ID).".into());
        return;
    };
    {
        let mut state = STATE.lock().unwrap();
        if matches!(*state, State::Starting | State::Code(_) | State::Finishing) {
            return;
        }
        *state = State::Starting;
    }
    let spawned = std::thread::Builder::new()
        .name("Microsoft sign-in".into())
        .spawn(move || {
            let result = sign_in(client);
            *STATE.lock().unwrap() = match result {
                Ok(name) => State::Done(name),
                Err(e) => State::Failed(e),
            };
        });
    if spawned.is_err() {
        *STATE.lock().unwrap() = State::Failed("Could not start the sign-in.".into());
    }
}

fn sign_in(client: &str) -> Result<String, String> {
    let agent = agent(Duration::from_secs(20));
    let (status, v) = send(
        agent.post(&format!("{MICROSOFT}/devicecode")),
        Some(Body::Form(vec![("client_id", client), ("scope", SCOPE)])),
        "Microsoft",
    )?;
    let (200, Some(user_code), Some(device_code)) = (
        status,
        str_field(&v, "user_code"),
        str_field(&v, "device_code"),
    ) else {
        return Err(oauth_error(&v));
    };
    let mut interval = v.get("interval").and_then(Value::as_u64).unwrap_or(5).max(1);
    let expires_at = now() + v.get("expires_in").and_then(Value::as_u64).unwrap_or(900);
    *STATE.lock().unwrap() = State::Code(Code {
        user_code,
        verification_uri: str_field(&v, "verification_uri")
            .unwrap_or_else(|| "https://www.microsoft.com/link".into()),
    });
    let ms = loop {
        std::thread::sleep(Duration::from_secs(interval));
        if now() > expires_at {
            return Err("The sign-in code expired. Try again.".into());
        }
        let (status, v) = send(
            agent.post(&format!("{MICROSOFT}/token")),
            Some(Body::Form(vec![
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", client),
                ("device_code", &device_code),
            ])),
            "Microsoft",
        )?;
        match v.get("error").and_then(Value::as_str) {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                interval += 5;
                continue;
            }
            _ => break ms_tokens(status, &v)?,
        }
    };
    *STATE.lock().unwrap() = State::Finishing;
    let mc = minecraft_login(&agent, &ms.access)?;
    if !owns_game(&agent, &mc.token)? {
        return Err("This account doesn't own Minecraft: Java Edition.".into());
    }
    let (uuid, name) = profile(&agent, &mc.token)?
        .ok_or("This account has no Minecraft profile yet (create one at minecraft.net).")?;
    save(&Saved {
        refresh_token: ms.refresh,
        minecraft_token: mc.token,
        minecraft_expires_at: mc.expires_at,
        name: name.clone(),
        uuid,
        xuid: mc.xuid,
    })?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_is_the_plain_page() {
        let code = Code {
            user_code: "ABCD1234".into(),
            verification_uri: "https://www.microsoft.com/link".into(),
        };
        assert_eq!(code.link(), "https://www.microsoft.com/link");
    }

    #[test]
    fn a_saved_account_makes_a_session() {
        let saved = Saved {
            refresh_token: "r".into(),
            minecraft_token: "t".into(),
            minecraft_expires_at: now() + 86400,
            name: "Steve".into(),
            uuid: "0123456789abcdef0123456789abcdef".into(),
            xuid: None,
        };
        let session = session_of(&saved).expect("session");
        assert_eq!(session.name, "Steve");
        assert_eq!(session.uuid, 0x0123456789abcdef0123456789abcdef);
    }
}
