//! What `topbar` sends on stdin: NUL-terminated fields `cookie`, `user`, `own` or `other`, `message`.
//! The pipe then stays open; its end means that the request was withdrawn (or `topbar` died).
//! The cookie travels this way because arguments are visible to other processes.

use crate::model::Request;
use std::io::{self, BufRead};

const FIELD_END: u8 = 0;
const OWN_ACCOUNT: &str = "own";

pub fn read(input: &mut impl BufRead) -> io::Result<Request> {
    let mut field = || -> io::Result<String> {
        let mut bytes = Vec::new();
        input.read_until(FIELD_END, &mut bytes)?;
        if bytes.pop() != Some(FIELD_END) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        String::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData.into())
    };
    Ok(Request { cookie: field()?, user: field()?, is_own_account: field()? == OWN_ACCOUNT, message: field()? })
}

/// Blocks until the sender closes the pipe.
pub fn wait_for_withdrawal(mut input: impl BufRead) {
    let _ = io::copy(&mut input, &mut io::sink());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_all_fields() {
        let request = read(&mut "c-1\0ada\0own\0Two\nlines\0".as_bytes()).unwrap();
        assert_eq!((request.cookie.as_str(), request.user.as_str()), ("c-1", "ada"));
        assert!(request.is_own_account && request.message == "Two\nlines");
    }

    #[test]
    fn rejects_truncated_requests() {
        assert!(read(&mut "c-1\0ada\0own\0cut off".as_bytes()).is_err());
        assert!(read(&mut "".as_bytes()).is_err());
    }
}
