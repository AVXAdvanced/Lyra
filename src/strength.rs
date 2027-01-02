//! How hard a password is made to guess: the cost of scrypt, which turns it
//! into a key.
//!
//! age picks a cost by timing one very short calculation. If the computer is
//! busy at that moment the calculation looks slow, and the package ends up
//! with much weaker protection than usual. So Lyra picks the cost itself: from
//! the fastest of several tries, and never below [`MIN`].

use std::time::{Duration, Instant};

use age::scrypt::{Identity, Recipient};
use age::secrecy::SecretString;

/// The lowest cost (log2 N) used for anything new: 256 MiB of memory, and
/// about a second on a slow computer.
pub(crate) const MIN: u8 = 18;
/// The highest cost used for anything new: 1 GiB of memory. A faster computer
/// could do more in the time, but a smaller one has to be able to open it.
const MAX_NEW: u8 = 20;
/// The highest cost accepted when opening something, which Lyra up to 0.14.0
/// could also pick. The cost is up to whoever made a package, and each step
/// doubles the memory it takes: this one is 4 GiB, and age would accept far
/// more on a fast computer.
pub(crate) const MAX: u8 = 22;

/// How long deriving a key should take.
const TARGET: Duration = Duration::from_secs(1);
/// What's timed: about a millisecond each.
const SAMPLE_LOG_N: u8 = 10;
const SAMPLES: usize = 12;

/// For locking something with a password. `cost` overrides the cost, for tests.
pub(crate) fn recipient(passphrase: SecretString, cost: Option<u8>) -> Recipient {
    let mut recipient = Recipient::new(passphrase);
    recipient.set_work_factor(cost.unwrap_or_else(|| cost_for(fastest_sample())));
    recipient
}

/// For opening something that's locked with a password.
pub(crate) fn identity(passphrase: SecretString) -> Identity {
    let mut identity = Identity::new(passphrase);
    identity.set_max_work_factor(MAX);
    identity
}

/// The cost that takes about [`TARGET`], if a sample takes `sample`: each step
/// takes twice as long as the one before.
fn cost_for(sample: Duration) -> u8 {
    let mut time = sample;
    let mut cost = SAMPLE_LOG_N;
    while time < TARGET && cost < MAX_NEW {
        time *= 2;
        cost += 1;
    }
    cost.max(MIN)
}

/// Whatever else the computer is doing can only make a sample slower, so the
/// fastest is the closest to what it can really do.
fn fastest_sample() -> Duration {
    // the parameters age uses
    let params = scrypt::Params::new(SAMPLE_LOG_N, 8, 1).expect("valid parameters");
    let sample = || {
        let start = Instant::now();
        let mut key = [0u8; 32];
        scrypt::scrypt(b"", b"", &params, &mut key).expect("valid length");
        std::hint::black_box(key);
        start.elapsed()
    };
    (0..SAMPLES).map(|_| sample()).min().unwrap_or(TARGET)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cost_follows_the_speed_within_limits() {
        assert_eq!(cost_for(Duration::from_micros(1000)), 20);
        assert_eq!(cost_for(Duration::from_micros(2000)), 19);
        // a stalled or very slow computer doesn't weaken anything
        assert_eq!(cost_for(Duration::from_millis(100)), MIN);
        assert_eq!(cost_for(Duration::from_secs(60)), MIN);
        // nor does one that's too fast to measure run off
        assert_eq!(cost_for(Duration::ZERO), MAX_NEW);
        assert_eq!(cost_for(Duration::from_micros(250)), MAX_NEW);
    }
}
