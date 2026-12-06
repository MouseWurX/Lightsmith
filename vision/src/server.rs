//! The helper's side of the pipe: read a request, run the engine, answer, until the pipe closes or "quit".
use crate::engine::Engine;
use crate::protocol::{answer_err, answer_ok, read_request, Request};
use std::io::{BufRead, Write};
use std::time::Instant;

pub fn serve(r: &mut impl BufRead, w: &mut impl Write, engine: &mut dyn Engine) -> std::io::Result<()> {
    loop {
        let answer = match read_request(r) {
            Ok(None) | Ok(Some(Request::Quit)) => return Ok(()),
            Ok(Some(Request::Threads { id, threads })) => {
                engine.set_threads(threads);
                answer_ok(id, None, None)
            }
            Ok(Some(Request::Describe { id, frame, options })) => {
                let t = Instant::now();
                match engine.describe(&frame, &options) {
                    Ok(record) => answer_ok(id, Some(record), Some(t.elapsed().as_secs_f64() * 1000.0)),
                    Err(e) => answer_err(id, &e),
                }
            }
            Err((id, e)) => {
                // A request that could not be read leaves the pipe out of step: say why, then stop.
                writeln!(w, "{}", answer_err(id, &e))?;
                w.flush()?;
                return Ok(());
            }
        };
        writeln!(w, "{answer}")?;
        w.flush()?;
    }
}
