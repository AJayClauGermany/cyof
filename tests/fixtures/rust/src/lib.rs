//! A shop. See [`Store::place`] and [the web](https://example.com).

mod order;
pub mod store;

pub use order::{Order, parse};
pub use store::Store;

const LIMIT: usize = 3;

fn helper() -> usize {
    LIMIT
}

use std::fmt;

/// Error with <b>markup</b> in its docs.
///
/// # Details
/// [bad](javascript:alert(1))
#[derive(Debug)]
pub struct Error;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", helper())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helps() {
        assert_eq!(helper(), LIMIT);
    }
}
