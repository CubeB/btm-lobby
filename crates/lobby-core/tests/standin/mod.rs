//! A relay inside the test process, which can answer what it wasn't asked.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use nostr::prelude::{Event, Filter};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Answers each message after this long.
    Lag(Duration),
    /// Answers every question with all it has, whatever was asked.
    Anything,
}

pub struct Relay {
    pub url: String,
    stored: Arc<Mutex<Vec<Event>>>,
}

impl Relay {
    pub async fn start(kind: Kind) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let stored: Arc<Mutex<Vec<Event>>> = Arc::default();
        let events = stored.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(serve(tcp, kind, events.clone()));
            }
        });
        Self { url, stored }
    }

    pub fn events(&self) -> Vec<Event> {
        self.stored.lock().unwrap().clone()
    }

    pub fn add(&self, event: Event) {
        self.stored.lock().unwrap().push(event);
    }
}

async fn serve(tcp: TcpStream, kind: Kind, stored: Arc<Mutex<Vec<Event>>>) {
    let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else {
        return;
    };
    let (mut write, mut read) = ws.split();
    while let Some(Ok(message)) = read.next().await {
        let Ok(text) = message.to_text() else {
            continue;
        };
        let Ok(Value::Array(parts)) = serde_json::from_str(text) else {
            continue;
        };
        if let Kind::Lag(wait) = kind {
            tokio::time::sleep(wait).await;
        }
        let answers = match parts[0].as_str() {
            Some("REQ") => {
                let filters: Vec<Filter> = parts[2..]
                    .iter()
                    .filter_map(|f| serde_json::from_value(f.clone()).ok())
                    .collect();
                let mut answers: Vec<Value> = stored
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|e| {
                        kind == Kind::Anything
                            || filters.iter().any(|f| f.match_event(e, Default::default()))
                    })
                    .map(|e| serde_json::from_str::<Value>(&e.as_json()).unwrap())
                    .map(|e| json!(["EVENT", parts[1], e]))
                    .collect();
                answers.push(json!(["EOSE", parts[1]]));
                answers
            }
            Some("EVENT") => {
                let Ok(event) = Event::from_json(parts[1].to_string()) else {
                    continue;
                };
                let id = event.id.to_hex();
                stored.lock().unwrap().push(event);
                vec![json!(["OK", id, true, ""])]
            }
            _ => continue,
        };
        for answer in answers {
            if write.send(Message::text(answer.to_string())).await.is_err() {
                return;
            }
        }
    }
}
