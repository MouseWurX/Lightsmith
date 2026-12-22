//! Asking the game to do something: `GameTelemetryService/TriggerGameAction`, one unary gRPC call per action, on the
//! same local server the telemetry comes from.
//!
//! The game takes these only when `server.game.telemetry.trigger.actions.enabled = 1` is in user.cfg (Voice commands
//! adds it) and only for actions it lists as triggerable. Request: `action_name` (1, string). Reply: `status` (1) and
//! `message` (2), as Cloud Imperium's Star Citizen SDK documents them for game 5.0 (api.proto), which also asks for
//! the telemetry passphrase on every call. Unproven in our lab, as we have yet to test.
use super::client::Framer;
use super::pb::{self, Val};
use bytes::Bytes;
use std::time::Duration;

pub const PATH: &str = "/sc.game.telemetry.v1.GameTelemetryService/TriggerGameAction";
const CONNECT: Duration = Duration::from_secs(3);

/// The game's answer, as a sentence when it didn't do it.
pub fn status(code: u64, message: &str) -> Result<(), String> {
    let why = match code {
        1 => return Ok(()),
        2 => "the game doesn't know that action",
        3 => "that control isn't available right now (are you in the pilot's seat?)",
        4 => "too many actions at once; try again in a moment",
        6 => "that action can't be held",
        7 => "the game doesn't allow that action from outside",
        _ => "the game couldn't do it",
    };
    Err(if message.trim().is_empty() { format!("{why}.") } else { format!("{why} ({}).", message.trim()) })
}

/// The request message for an action.
pub fn request(name: &str) -> Vec<u8> {
    let mut m = Vec::new();
    m.push(0x0A);
    let mut n = name.len();
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 { m.push(b); break; }
        m.push(b | 0x80);
    }
    m.extend_from_slice(name.as_bytes());
    m
}

/// Reads the reply message.
pub fn reply(m: &[u8]) -> Result<(), String> {
    let (mut code, mut msg) = (0u64, String::new());
    for (n, v) in pb::fields(m) {
        match (n, v) {
            (1, v) => code = v.as_u64().unwrap_or(0),
            (2, Val::Bytes(b)) => msg = String::from_utf8_lossy(b).into_owned(),
            _ => {}
        }
    }
    status(code, &msg)
}

/// Sends one action to the game at `addr` ("127.0.0.1:2942"), with the telemetry passphrase when there is one.
pub fn trigger(addr: &str, pass: Option<&str>, name: &str) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build().map_err(|e| format!("couldn't start ({e})"))?;
    rt.block_on(async {
        let tcp = match tokio::time::timeout(CONNECT, tokio::net::TcpStream::connect(addr)).await {
            Err(_) => return Err("the game didn't answer".to_string()),
            Ok(Err(_)) => return Err("the game isn't running with telemetry on".to_string()),
            Ok(Ok(t)) => t,
        };
        let (client, conn) = tokio::time::timeout(CONNECT, h2::client::handshake(tcp)).await
            .map_err(|_| "the game didn't finish connecting".to_string())?
            .map_err(|e| format!("couldn't connect to the game ({e})"))?;
        let driver = tokio::spawn(async move { let _ = conn.await; });
        let r = call(addr, pass, client, name).await;
        driver.abort();
        r
    })
}

async fn call(addr: &str, pass: Option<&str>, client: h2::client::SendRequest<Bytes>, name: &str) -> Result<(), String> {
    let req = super::client::request(addr, PATH, pass)?;
    let mut client = client.ready().await.map_err(|e| format!("the game refused ({e})"))?;
    let (resp, mut send) = client.send_request(req, false).map_err(|e| format!("the game refused ({e})"))?;
    let m = request(name);
    let mut body = vec![0];
    body.extend_from_slice(&(m.len() as u32).to_be_bytes());
    body.extend_from_slice(&m);
    send.send_data(Bytes::from(body), true).map_err(|e| format!("the game refused ({e})"))?;
    let resp = tokio::time::timeout(CONNECT, resp).await.map_err(|_| "the game didn't answer".to_string())?
        .map_err(|e| format!("the game refused ({e})"))?;
    if let Some(code) = resp.headers().get("grpc-status").and_then(|v| v.to_str().ok()).filter(|c| *c != "0") {
        return Err(refused(code));
    }
    let mut body = resp.into_body();
    let mut framer = Framer::default();
    while let Some(chunk) = tokio::time::timeout(CONNECT, body.data()).await.map_err(|_| "the game didn't answer".to_string())? {
        let chunk = chunk.map_err(|e| format!("the answer broke off ({e})"))?;
        let _ = body.flow_control().release_capacity(chunk.len());
        framer.push(&chunk);
        if let Some(m) = framer.next_message()? {
            return reply(&m);
        }
    }
    if let Ok(Ok(Some(t))) = tokio::time::timeout(CONNECT, body.trailers()).await {
        if let Some(code) = t.get("grpc-status").and_then(|v| v.to_str().ok()).filter(|c| *c != "0") {
            return Err(refused(code));
        }
    }
    Err("the game gave no answer".into())
}

fn refused(code: &str) -> String {
    match code {
        "12" => "this game version doesn't take actions from outside".into(),
        "7" | "9" => "game actions are off in user.cfg; turn on Voice commands and restart the game".into(),
        "16" | "8" | "14" => super::client::status_words(code, ""),
        c => format!("the game refused (gRPC status {c})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::copilot::live::client::tests::fake_game;

    #[test]
    fn an_action_goes_to_the_game_and_its_answer_is_read() {
        let mut ok = Vec::new();
        ok.extend_from_slice(&[0x08, 0x01]);
        let (addr, game) = fake_game(vec![ok], "0");
        assert_eq!(trigger(&addr, None, "v_set_mining_mode"), Ok(()));
        assert_eq!(game.join().unwrap().as_deref(), Some(format!("{PATH} application/grpc").as_str()));
        let mut inactive = vec![0x08, 0x03, 0x12, 0x02];
        inactive.extend_from_slice(b"no");
        let (addr, game) = fake_game(vec![inactive], "0");
        assert!(trigger(&addr, None, "v_set_mining_mode").unwrap_err().contains("pilot's seat"));
        game.join().unwrap();
        let (addr, game) = fake_game(vec![], "12");
        assert!(trigger(&addr, None, "v_lights_on").unwrap_err().contains("doesn't take actions"));
        game.join().unwrap();
        let (addr, game) = fake_game(vec![], "16");
        assert!(trigger(&addr, Some("old"), "v_lights_on").unwrap_err().contains("passphrase"));
        assert!(game.join().unwrap().unwrap().ends_with("Bearer old"));
    }

    #[test]
    fn the_request_names_the_action() {
        assert_eq!(request("v_lights"), [&[0x0A, 8][..], b"v_lights"].concat());
        let long = "x".repeat(200);
        assert_eq!(&request(&long)[..3], &[0x0A, 0xC8, 0x01]);
        assert_eq!(reply(&[0x08, 0x02]).unwrap_err(), "the game doesn't know that action.");
    }
}
