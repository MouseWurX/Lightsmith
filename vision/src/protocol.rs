//! The helper's pipe. Each request is one JSON line; a `describe` request is followed by exactly `bytes` bytes of
//! packed RGB. Each answer is one JSON line.
//!
//! ```text
//! -> {"id":1,"op":"describe","width":1920,"height":1080,"bytes":6220800,"options":{..},"language":null,"keywords":null}
//!    <6220800 bytes of RGB>
//! <- {"id":1,"ok":true,"record":{..},"ms":41.2}
//! -> {"id":2,"op":"threads","threads":2}
//! <- {"id":2,"ok":true}
//! -> {"id":3,"op":"quit"}
//! ```
//!
//! An engine error answers `{"id":n,"ok":false,"error":"..."}` and the helper keeps serving. A request it can't read
//! answers the same way and then ends the pipe, since the bytes after it can no longer be trusted.
use crate::{Frame, Options};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

/// Largest picture the pipe takes: 8K RGB. Anything bigger is refused before it is read.
pub const MAX_BYTES: u64 = 7680 * 4320 * 3;

#[derive(Debug, PartialEq)]
pub enum Request {
    Describe { id: u64, frame: Frame, options: Options },
    Threads { id: u64, threads: usize },
    Quit,
}

pub fn write_describe(w: &mut impl Write, id: u64, frame: &Frame, options: &Options) -> std::io::Result<()> {
    let mut head = options.to_wire();
    head["id"] = json!(id);
    head["op"] = json!("describe");
    head["width"] = json!(frame.width);
    head["height"] = json!(frame.height);
    head["bytes"] = json!(frame.rgb.len());
    writeln!(w, "{head}")?;
    w.write_all(&frame.rgb)?;
    w.flush()
}

pub fn write_threads(w: &mut impl Write, id: u64, threads: usize) -> std::io::Result<()> {
    writeln!(w, "{}", json!({"id": id, "op": "threads", "threads": threads}))?;
    w.flush()
}

pub fn write_quit(w: &mut impl Write) -> std::io::Result<()> {
    writeln!(w, "{}", json!({"op": "quit"}))?;
    w.flush()
}

/// The next request, or `None` when the pipe closed. A malformed request is an error with the id it named (0 if none).
pub fn read_request(r: &mut impl BufRead) -> Result<Option<Request>, (u64, String)> {
    let mut line = String::new();
    match r.read_line(&mut line) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(e) => return Err((0, format!("the pipe failed ({e})"))),
    }
    let head: Value = serde_json::from_str(line.trim()).map_err(|e| (0, format!("a request was not JSON ({e})")))?;
    let id = head["id"].as_u64().unwrap_or(0);
    match head["op"].as_str() {
        Some("quit") => Ok(Some(Request::Quit)),
        Some("threads") => {
            let threads = head["threads"].as_u64().filter(|t| (1..=256).contains(t)).ok_or((id, "threads must be 1 to 256".to_string()))?;
            Ok(Some(Request::Threads { id, threads: threads as usize }))
        }
        Some("describe") => {
            let bytes = head["bytes"].as_u64().ok_or((id, "a describe request needs bytes".to_string()))?;
            if bytes > MAX_BYTES {
                // Can't skip that many safely; the caller ends the pipe.
                return Err((id, format!("a picture of {bytes} bytes is bigger than the helper takes ({MAX_BYTES})")));
            }
            let mut rgb = vec![0u8; bytes as usize];
            r.read_exact(&mut rgb).map_err(|e| (id, format!("the picture was cut short ({e})")))?;
            let width = head["width"].as_u64().unwrap_or(0) as u32;
            let height = head["height"].as_u64().unwrap_or(0) as u32;
            let frame = Frame::new(width, height, rgb).map_err(|e| (id, e))?;
            Ok(Some(Request::Describe { id, frame, options: Options::from_wire(&head) }))
        }
        other => Err((id, format!("unknown request {:?}", other.unwrap_or("")))),
    }
}

pub fn answer_ok(id: u64, record: Option<Value>, ms: Option<f64>) -> Value {
    let mut a = json!({"id": id, "ok": true});
    if let Some(r) = record {
        a["record"] = r;
    }
    if let Some(ms) = ms {
        a["ms"] = json!((ms * 10.0).round() / 10.0);
    }
    a
}

pub fn answer_err(id: u64, error: &str) -> Value {
    json!({"id": id, "ok": false, "error": error})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::StandIn;
    use std::io::Cursor;

    #[test]
    fn requests_round_trip_through_the_server() {
        let mut pipe = Vec::new();
        let frame = Frame::new(2, 1, vec![1, 2, 3, 4, 5, 6]).unwrap();
        write_threads(&mut pipe, 1, 3).unwrap();
        write_describe(&mut pipe, 2, &frame, &Options::text_only()).unwrap();
        write_quit(&mut pipe).unwrap();
        write_threads(&mut pipe, 9, 3).unwrap(); // after quit: never read
        let mut out = Vec::new();
        let mut engine = StandIn::default();
        crate::server::serve(&mut Cursor::new(pipe), &mut out, &mut engine).unwrap();
        let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], json!({"id": 1, "ok": true}));
        assert_eq!(lines[1]["id"], 2);
        assert_eq!(lines[1]["record"]["threads"], 3);
        assert_eq!(engine.calls, 1);
    }

    #[test]
    fn a_bad_request_is_answered_and_ends_the_pipe() {
        for bad in [
            "not json\n".to_string(),
            "{\"id\":4,\"op\":\"describe\",\"width\":2,\"height\":2,\"bytes\":12}\nshort".to_string(),
            format!("{{\"id\":5,\"op\":\"describe\",\"bytes\":{}}}\n", MAX_BYTES + 1),
            "{\"id\":6,\"op\":\"threads\",\"threads\":0}\n".to_string(),
            "{\"id\":7,\"op\":\"dance\"}\n".to_string(),
        ] {
            let mut out = Vec::new();
            crate::server::serve(&mut Cursor::new(bad.into_bytes()), &mut out, &mut StandIn::default()).unwrap();
            let lines: Vec<&str> = std::str::from_utf8(&out).unwrap().lines().collect();
            assert_eq!(lines.len(), 1);
            assert_eq!(serde_json::from_str::<Value>(lines[0]).unwrap()["ok"], false);
        }
    }
}
