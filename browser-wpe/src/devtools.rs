//! A client for WebKit's inspector protocol: the same one WebKit's own inspector speaks, over a
//! WebSocket to the inspector server. The panels in the window are drawn from what comes back.

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use serde_json::{json, Value};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Sender, TryRecvError};
use std::time::Duration;
use tungstenite::{Error as WsError, Message};

pub enum Out {
    Call { tag: u64, method: String, params: Value },
    Stop,
}

pub enum Ev {
    /// The page is there to talk to.
    Open,
    /// The page was replaced by another (a reload): everything asked has to be asked again.
    Committed,
    Closed,
    Event { method: String, params: Value },
    Reply { tag: u64, result: Value, error: Option<String> },
}

pub struct Client {
    out: Sender<Out>,
    next: u64,
}

impl Client {
    /// Ask the page something; the answer comes back as `Ev::Reply` with this tag.
    pub fn call(&mut self, method: &str, params: Value) -> u64 {
        self.next += 1;
        let tag = self.next;
        let _ = self.out.send(Out::Call { tag, method: method.to_string(), params });
        tag
    }

    pub fn stop(&self) {
        let _ = self.out.send(Out::Stop);
    }
}

/// Connect to the inspector server's socket for one page (`path` is like "/socket/1/1/WebPage").
pub fn connect(port: u16, path: &str) -> (Client, UnboundedReceiver<Ev>) {
    let (out_tx, out_rx) = channel::<Out>();
    let (ev_tx, ev_rx) = unbounded::<Ev>();
    let path = path.to_string();
    std::thread::Builder::new()
        .name("devtools".into())
        .spawn(move || run(port, &path, out_rx, ev_tx))
        .expect("devtools thread");
    (Client { out: out_tx, next: 0 }, ev_rx)
}

fn run(port: u16, path: &str, out: std::sync::mpsc::Receiver<Out>, ev: UnboundedSender<Ev>) {
    let Ok(stream) = TcpStream::connect(("127.0.0.1", port)) else {
        let _ = ev.unbounded_send(Ev::Closed);
        return;
    };
    let _ = stream.set_nodelay(true);
    let Ok((mut ws, _)) = tungstenite::client(format!("ws://127.0.0.1:{port}{path}"), stream) else {
        let _ = ev.unbounded_send(Ev::Closed);
        return;
    };
    // After the handshake, reads give up after a moment so commands can be sent between them.
    let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(25)));
    let mut target: Option<String> = None;
    let mut queued: Vec<(u64, String, Value)> = vec![];
    let send_call = |ws: &mut tungstenite::WebSocket<TcpStream>, target: &str, tag: u64, method: &str, params: &Value| -> bool {
        let inner = json!({ "id": tag, "method": method, "params": params }).to_string();
        let outer = json!({ "id": 1_000_000 + tag, "method": "Target.sendMessageToTarget", "params": { "targetId": target, "message": inner } }).to_string();
        ws.send(Message::text(outer)).is_ok()
    };
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                let Ok(m) = serde_json::from_str::<Value>(&t) else { continue };
                match m["method"].as_str() {
                    Some("Target.targetCreated") => {
                        if m["params"]["targetInfo"]["isProvisional"] != true && target.is_none() {
                            target = m["params"]["targetInfo"]["targetId"].as_str().map(str::to_string);
                            let _ = ev.unbounded_send(Ev::Open);
                            if let Some(tg) = target.clone() {
                                for (tag, method, params) in queued.drain(..) {
                                    send_call(&mut ws, &tg, tag, &method, &params);
                                }
                            }
                        }
                    }
                    Some("Target.didCommitProvisionalTarget") => {
                        if let Some(n) = m["params"]["newTargetId"].as_str() {
                            target = Some(n.to_string());
                            let _ = ev.unbounded_send(Ev::Committed);
                        }
                    }
                    Some("Target.targetDestroyed") => {
                        if m["params"]["targetId"].as_str() == target.as_deref() {
                            let _ = ev.unbounded_send(Ev::Closed);
                        }
                    }
                    Some("Target.dispatchMessageFromTarget") => {
                        let Some(inner) = m["params"]["message"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()) else { continue };
                        if let Some(tag) = inner["id"].as_u64() {
                            let error = inner["error"]["message"].as_str().map(str::to_string);
                            let _ = ev.unbounded_send(Ev::Reply { tag, result: inner["result"].clone(), error });
                        } else if let Some(method) = inner["method"].as_str() {
                            let _ = ev.unbounded_send(Ev::Event { method: method.to_string(), params: inner["params"].clone() });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => {
                let _ = ev.unbounded_send(Ev::Closed);
                return;
            }
            Ok(_) => {}
            Err(WsError::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => {
                let _ = ev.unbounded_send(Ev::Closed);
                return;
            }
        }
        loop {
            match out.try_recv() {
                Ok(Out::Call { tag, method, params }) => match target.clone() {
                    Some(tg) => {
                        send_call(&mut ws, &tg, tag, &method, &params);
                    }
                    None => queued.push((tag, method, params)),
                },
                Ok(Out::Stop) => {
                    let _ = ws.close(None);
                    return;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
    }
}
