//! The calls a miner needs from a node: GET /api/status, GET /api/work and POST /api/work (chain/api.js).
//! Plain HTTP, meant for your own node. Nothing else is contacted.

use crate::backend::Result;
use crate::pow::{Hash, Header, HEADER_SIZE};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Clone)]
pub struct Node {
    host: String, // host:port
}

pub struct Work {
    pub header: Header,
    pub target: Hash,
}

impl Work {
    /// Id of the block this work builds on.
    pub fn previous(&self) -> String {
        crate::hex(&self.header[5..37])
    }
}

pub struct Status {
    pub network: String,
    pub height: u64,
    pub tip: String,
    pub peers: u64,
    pub synced: bool,
    pub paused: bool,
    /// Work of the node's chain as a share of the most work it has heard of, 0 to 1.
    pub progress: f64,
    /// Tries the next block needs on average (`difficulty`), for the odds line. None from a node that doesn't say.
    pub difficulty: Option<f64>,
}

impl Status {
    /// True when the node has the whole chain and talks to other nodes (or runs a network that needs none).
    pub fn ready(&self) -> bool {
        self.synced && !self.paused
    }
}

impl Node {
    pub fn new(url: &str) -> Result<Self> {
        let host = url.strip_prefix("http://").ok_or("the node URL must start with http://")?.trim_end_matches('/');
        if host.is_empty() || host.contains(['/', ' ', '\r', '\n']) {
            return Err("the node URL must look like http://127.0.0.1:4210".into());
        }
        Ok(Self { host: host.to_string() })
    }

    fn request(&self, method: &str, path: &str, body: &str) -> Result<Value> {
        let failed = |e: std::io::Error| format!("node {}: {e}", self.host);
        let at = self.host.to_socket_addrs().map_err(failed)?.next().ok_or("the node's host name has no address")?;
        let mut stream = TcpStream::connect_timeout(&at, Duration::from_secs(5)).map_err(failed)?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(failed)?;
        stream.set_write_timeout(Some(Duration::from_secs(10))).map_err(failed)?;
        // HTTP/1.0: the node answers with the whole body and closes, with no chunked encoding to undo.
        write!(
            stream,
            "{method} {path} HTTP/1.0\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.host,
            body.len()
        )
        .map_err(failed)?;
        let mut answer = String::new();
        stream.take(1 << 20).read_to_string(&mut answer).map_err(failed)?;
        let (head, body) = answer.split_once("\r\n\r\n").ok_or("the node's answer is not HTTP")?;
        let status = head.split_whitespace().nth(1).unwrap_or("");
        let value: Value = serde_json::from_str(body).map_err(|_| format!("the node answered {status} without JSON"))?;
        if status != "200" {
            let why = value["error"].as_str().unwrap_or("no reason given");
            return Err(format!("the node answered {status}: {why}"));
        }
        Ok(value)
    }

    pub fn status(&self) -> Result<Status> {
        let value = self.request("GET", "/api/status", "")?;
        let text = |key: &str| value[key].as_str().map(str::to_string).ok_or(format!("status without {key}"));
        let work = |key: &str| value["sync"][key].as_str().and_then(|v| v.parse::<f64>().ok());
        Ok(Status {
            network: text("network")?,
            height: value["height"].as_u64().ok_or("status without height")?,
            tip: text("tip")?,
            peers: value["peers"].as_u64().unwrap_or(0),
            synced: value["synced"].as_bool().ok_or("this node does not say whether it is synced; use node 1.0.0 or later")?,
            paused: value["miningPaused"].as_bool().ok_or("status without miningPaused")?,
            progress: match (work("work"), work("best")) {
                (Some(have), Some(best)) if best > 0.0 => (have / best).min(1.0),
                _ => 0.0,
            },
            difficulty: value["difficulty"].as_str().and_then(|v| v.parse::<f64>().ok()).filter(|d| *d > 0.0),
        })
    }

    /// Work for a block that pays `address` (32 bytes). The header is checked to name that address.
    pub fn work(&self, address: &[u8; 32]) -> Result<Work> {
        let path = format!("/api/work?miner=0x{}", crate::hex(address));
        let value = self.request("GET", &path, "")?;
        let header: Header = crate::unhex::<HEADER_SIZE>(value["header"].as_str().ok_or("work without a header")?)?;
        let target: Hash = crate::unhex::<32>(value["target"].as_str().ok_or("work without a target")?)?;
        if header[0] != 1 {
            return Err(format!("unknown block version {}; this miner needs an update", header[0]));
        }
        if header[69..101] != address[..] {
            return Err("the node's work pays a different address; not mining it".into());
        }
        Ok(Work { header, target })
    }

    /// Sends a solved header; returns the height and id of the accepted block.
    pub fn submit(&self, header: &Header) -> Result<(u64, String)> {
        let body = format!("{{\"header\":\"{}\"}}", crate::hex(header));
        let value = self.request("POST", "/api/work", &body)?;
        let height = value["height"].as_u64().ok_or("accepted without a height")?;
        Ok((height, value["id"].as_str().unwrap_or("").to_string()))
    }
}
