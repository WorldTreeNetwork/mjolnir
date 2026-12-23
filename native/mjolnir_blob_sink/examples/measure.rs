//! Measure one download against a synthetic object.
//!
//!     cargo run --release --example measure -- fetch DIR BYTES WINDOW
//!
//! The proof bodies come from a child process over a pipe, so this process's
//! memory is the decoder and the sink. Offline.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

#[path = "../tests/support/mod.rs"]
mod support;

use std::io::{BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

use mjolnir_blob_sink::{Options, SparseSink};
use mjolnir_blob_transfer::Pin;
use support::Object;

fn u64_of<R: Read>(r: &mut R) -> Option<u64> {
    let mut b = [0; 8];
    r.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

fn serve(len: u64) {
    let o = Object::new(len, 42);
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    out.write_all(&o.pin().root).unwrap();
    out.flush().unwrap();
    while let (Some(a), Some(b)) = (u64_of(&mut input), u64_of(&mut input)) {
        let body = o.body(a, b);
        out.write_all(&(body.len() as u64).to_le_bytes()).unwrap();
        out.write_all(&body).unwrap();
        out.flush().unwrap();
    }
}

fn rss_mib() -> f64 {
    let me = std::process::id().to_string();
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &me])
        .output()
        .unwrap();
    let kib: f64 = String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    kib / 1024.0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "serve" {
        return serve(args[1].parse().unwrap());
    }
    let dest = std::path::Path::new(&args[1]).join("measure.out");
    let (len, window): (u64, u64) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["serve", &args[2]])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ask = child.stdin.take().unwrap();
    let mut answer = BufReader::new(child.stdout.take().unwrap());
    let mut root = [0; 32];
    answer.read_exact(&mut root).unwrap();
    let pin = Pin { root, len };
    let opts = Options {
        max_window: window,
        ..Options::default()
    };

    println!("start rss {:.1} MiB", rss_mib());
    let (sink, _) = SparseSink::open(&dest, pin, opts).unwrap();
    let (mut at, mut peak, mut waited) = (0, 0f64, 0f64);
    let t = Instant::now();
    while at < len {
        let end = (at + window).min(len);
        let w = Instant::now();
        ask.write_all(&at.to_le_bytes()).unwrap();
        ask.write_all(&end.to_le_bytes()).unwrap();
        let n = u64_of(&mut answer).unwrap();
        waited += w.elapsed().as_secs_f64();
        sink.receive(at, end, (&mut answer).take(n)).unwrap();
        at = end;
        peak = peak.max(rss_mib());
    }
    let secs = t.elapsed().as_secs_f64();
    println!(
        "fetch {secs:.1} s, of which {waited:.1} s waiting for the generator; rss {peak:.1} MiB"
    );
    drop(sink);
    let t = Instant::now();
    let (sink, r) = SparseSink::open(&dest, pin, opts).unwrap();
    println!(
        "reopen {:.1} s, {r:?}, rss {:.1} MiB",
        t.elapsed().as_secs_f64(),
        rss_mib()
    );
    let t = Instant::now();
    println!("{:?}", sink.publish().unwrap());
    println!(
        "publish {:.1} s, rss {:.1} MiB",
        t.elapsed().as_secs_f64(),
        rss_mib()
    );
    drop(ask);
    // Not reaped on purpose: `time -l` would add the generator's peak to ours.
    std::mem::forget(child);
}
