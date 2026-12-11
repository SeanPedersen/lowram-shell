//! greetd IPC (`greetd-ipc(7)`): length-prefixed JSON over `$GREETD_SOCK`, and the dialogue that
//! turns one typed answer into a started session or a follow-up question.

use auth_ui::{Reply, Secret};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

const MAX_RESPONSE_BYTES: u32 = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct StartSession {
    pub command: Vec<String>,
    pub environment: Vec<String>,
}

pub trait Transport {
    fn exchange(&mut self, request: Value) -> Result<Value, String>;
}

pub struct Socket(UnixStream);

impl Socket {
    pub fn connect() -> Result<Self, String> {
        let path = std::env::var_os("GREETD_SOCK").ok_or("GREETD_SOCK is not set (start me through greetd)")?;
        UnixStream::connect(path).map(Self).map_err(|error| format!("cannot reach greetd: {error}"))
    }
}

impl Transport for Socket {
    fn exchange(&mut self, request: Value) -> Result<Value, String> {
        let fail = |error: std::io::Error| format!("greetd connection: {error}");
        let body = request.to_string();
        let length = u32::try_from(body.len()).map_err(|_| "request too large")?;
        self.0.write_all(&length.to_ne_bytes()).map_err(fail)?;
        self.0.write_all(body.as_bytes()).map_err(fail)?;

        let mut header = [0; 4];
        self.0.read_exact(&mut header).map_err(fail)?;
        let length = u32::from_ne_bytes(header);
        if length > MAX_RESPONSE_BYTES {
            return Err("greetd sent an oversized response".to_owned());
        }
        let mut body = vec![0; length as usize];
        self.0.read_exact(&mut body).map_err(fail)?;
        serde_json::from_slice(&body).map_err(|error| format!("greetd response: {error}"))
    }
}

pub struct Conversation<T: Transport> {
    transport: T,
    /// A session exists and greetd is waiting for the answer to a follow-up question.
    awaiting_answer: bool,
}

impl<T: Transport> Conversation<T> {
    pub fn new(transport: T) -> Self {
        Self { transport, awaiting_answer: false }
    }

    pub fn cancel(&mut self) {
        self.awaiting_answer = false;
        let _ = self.transport.exchange(json!({ "type": "cancel_session" }));
    }

    pub fn answer(&mut self, username: &str, secret: &Secret, start: &StartSession) -> Reply {
        self.try_answer(username, secret, start).unwrap_or_else(|error| {
            self.cancel();
            Reply::Denied(error)
        })
    }

    /// `Err` carries the message to show (empty = generic wrong-password text).
    fn try_answer(&mut self, username: &str, secret: &Secret, start: &StartSession) -> Result<Reply, String> {
        let answer = |text: Option<&str>| json!({ "type": "post_auth_message_response", "response": text });
        let mut unused = Some(secret.as_str());
        let mut response = if std::mem::take(&mut self.awaiting_answer) {
            self.transport.exchange(answer(unused.take()))?
        } else {
            self.transport.exchange(json!({ "type": "create_session", "username": username }))?
        };
        let mut notice = String::new();
        loop {
            let field = |name: &str| response.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
            match field("type").as_str() {
                "success" => break,
                "error" if field("error_type") == "auth_error" => return Err(notice),
                "error" => return Err(field("description")),
                "auth_message" => {}
                _ => return Err("unexpected response from greetd".to_owned()),
            }
            let message = field("auth_message");
            response = match field("auth_message_type").as_str() {
                "info" | "error" => {
                    notice = message;
                    self.transport.exchange(answer(None))?
                }
                kind => match unused.take() {
                    Some(text) => self.transport.exchange(answer(Some(text)))?,
                    None => {
                        self.awaiting_answer = true;
                        return Ok(Reply::Ask { prompt: message, visible: kind == "visible" });
                    }
                },
            };
        }
        let request = json!({ "type": "start_session", "cmd": start.command, "env": start.environment });
        let started = self.transport.exchange(request)?;
        if started.get("type").and_then(Value::as_str) != Some("success") {
            return Err(started.get("description").and_then(Value::as_str).unwrap_or("the session did not start").to_owned());
        }
        Ok(Reply::Granted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Script {
        responses: Vec<Value>,
        requests: Vec<String>,
    }

    impl Transport for Script {
        fn exchange(&mut self, request: Value) -> Result<Value, String> {
            self.requests.push(request["type"].as_str().unwrap_or_default().to_owned());
            Ok(self.responses.remove(0))
        }
    }

    fn run(responses: Vec<Value>) -> (Reply, Vec<String>) {
        let mut conversation = Conversation::new(Script { responses, requests: Vec::new() });
        let mut secret = Secret::default();
        secret.push("pw");
        let start = StartSession { command: vec!["labwc".into()], environment: Vec::new() };
        let reply = conversation.answer("ada", &secret, &start);
        (reply, conversation.transport.requests)
    }

    fn question(kind: &str) -> Value {
        json!({ "type": "auth_message", "auth_message_type": kind, "auth_message": "Password:" })
    }

    fn success() -> Value {
        json!({ "type": "success" })
    }

    #[test]
    fn password_leads_to_a_started_session() {
        let (reply, requests) = run(vec![question("secret"), success(), success()]);
        assert!(matches!(reply, Reply::Granted));
        assert_eq!(requests, ["create_session", "post_auth_message_response", "start_session"]);
    }

    #[test]
    fn wrong_password_cancels_the_session() {
        let error = json!({ "type": "error", "error_type": "auth_error", "description": "AUTH_ERR" });
        let (reply, requests) = run(vec![question("secret"), error, success()]);
        assert!(matches!(reply, Reply::Denied(message) if message.is_empty()));
        assert_eq!(requests.last().map(String::as_str), Some("cancel_session"));
    }

    #[test]
    fn second_question_is_passed_to_the_user() {
        let (reply, _) = run(vec![question("secret"), question("visible")]);
        assert!(matches!(reply, Reply::Ask { visible: true, .. }));
    }
}
