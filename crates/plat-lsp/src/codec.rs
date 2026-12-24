//! Message framing: HTTP-like headers, an empty line, then a JSON body.

use std::io;

use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _};

/// Anything larger is a sign that we lost track of the stream.
const MAX_BODY: usize = 1 << 30;

/// Reads the next message into `body`. Returns `false` if the stream ended between messages.
pub(crate) async fn read_message(
    input: &mut (impl AsyncBufRead + Unpin),
    body: &mut Vec<u8>,
) -> io::Result<bool> {
    let mut length = None;
    let mut line = Vec::new();
    for headers in 0.. {
        line.clear();
        if input.read_until(b'\n', &mut line).await? == 0 {
            return if headers == 0 { Ok(false) } else { Err(io::ErrorKind::UnexpectedEof.into()) };
        }
        let header = line.trim_ascii();
        if header.is_empty() {
            break;
        }
        let colon = header
            .iter()
            .position(|&byte| byte == b':')
            .ok_or_else(|| invalid("malformed header"))?;
        if header[..colon].eq_ignore_ascii_case(b"content-length") {
            let digits = std::str::from_utf8(header[colon + 1..].trim_ascii()).ok();
            length =
                digits.and_then(|digits| digits.parse().ok()).filter(|&length| length <= MAX_BODY);
        }
    }
    let length = length.ok_or_else(|| invalid("no usable Content-Length"))?;
    body.clear();
    body.resize(length, 0);
    input.read_exact(body).await?;
    Ok(true)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

pub(crate) fn frame(message: &impl Serialize) -> Vec<u8> {
    let body =
        serde_json::to_vec(message).expect("protocol messages contain nothing JSON cannot express");
    let mut framed = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    framed.extend(body);
    framed
}

#[cfg(test)]
mod tests {
    use tokio::io::BufReader;

    use super::*;

    async fn read_all(mut input: &[u8]) -> io::Result<Vec<String>> {
        // A one-byte buffer proves that message boundaries do not depend on how bytes arrive.
        let mut input = BufReader::with_capacity(1, &mut input);
        let (mut messages, mut body) = (Vec::new(), Vec::new());
        while read_message(&mut input, &mut body).await? {
            messages.push(String::from_utf8(body.clone()).unwrap());
        }
        Ok(messages)
    }

    #[tokio::test]
    async fn reads_back_what_it_frames() {
        let stream = [frame(&"héllo"), frame(&[1, 2]), frame(&())].concat();
        assert_eq!(read_all(&stream).await.unwrap(), ["\"héllo\"", "[1,2]", "null"]);
    }

    #[tokio::test]
    async fn accepts_other_headers_and_any_case() {
        let stream = b"Content-Type: application/json\r\ncontent-LENGTH:2\r\n\r\n{}";
        assert_eq!(read_all(stream).await.unwrap(), ["{}"]);
    }

    #[tokio::test]
    async fn rejects_garbage() {
        for bad in [
            &b"Content-Length: 5\r\n\r\n{}"[..],
            b"Content-Length: 2\r\n",
            b"Content-Length: many\r\n\r\n{}",
            b"Content-Length: 99999999999\r\n\r\n{}",
            b"Content-Type: x\r\n\r\n{}",
            b"thread 'main' panicked\r\n\r\n",
        ] {
            assert!(read_all(bad).await.is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
    }
}
