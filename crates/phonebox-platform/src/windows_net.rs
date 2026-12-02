//! Network rates through the PDH "Network Interface" counters. English
//! counter names keep this working on a localized Windows; the instance names
//! are the adapter descriptions, which is also what the original agent used
//! to leave virtual adapters out.

use super::pdh::{self, Query};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static NET: OnceLock<Mutex<Net>> = OnceLock::new();

pub(super) fn rates() -> (f64, f64) {
    let net = NET.get_or_init(|| Mutex::new(Net::new()));
    let mut net = net.lock().unwrap_or_else(|error| error.into_inner());
    net.sample()
}

struct Net {
    query: Option<Query>,
    received: isize,
    sent: isize,
    primed: bool,
    at: Option<Instant>,
    down: f64,
    up: f64,
}

impl Net {
    fn new() -> Self {
        let query = Query::open();
        let (received, sent) = match &query {
            Some(query) => (
                query
                    .add(r"\Network Interface(*)\Bytes Received/sec")
                    .unwrap_or(0),
                query
                    .add(r"\Network Interface(*)\Bytes Sent/sec")
                    .unwrap_or(0),
            ),
            None => (0, 0),
        };
        Self {
            query,
            received,
            sent,
            primed: false,
            at: None,
            down: 0.0,
            up: 0.0,
        }
    }

    fn sample(&mut self) -> (f64, f64) {
        let now = Instant::now();
        // Rate counters need two collections about a second apart; extra
        // /api/state calls reuse the last reading instead of producing a
        // spike over a few milliseconds.
        if self
            .at
            .is_some_and(|at| now.duration_since(at) < Duration::from_millis(900))
        {
            return (self.down, self.up);
        }
        let Some(query) = &self.query else {
            return (0.0, 0.0);
        };
        if !query.collect() {
            return (self.down, self.up);
        }
        self.at = Some(now);
        if !self.primed {
            self.primed = true;
            return (0.0, 0.0);
        }
        self.down = total(&pdh::values(self.received)).round();
        self.up = total(&pdh::values(self.sent)).round();
        (self.down, self.up)
    }
}

fn total(values: &[(String, f64)]) -> f64 {
    values
        .iter()
        .filter(|(instance, _)| counted(instance))
        .map(|(_, value)| *value)
        .sum()
}

/// The same adapters the original agent counts: real Ethernet/Wi-Fi links,
/// never the virtual switches, VPNs or Bluetooth PANs Windows also lists.
fn counted(instance: &str) -> bool {
    let lower = instance.to_ascii_lowercase();
    ![
        "loopback",
        "isatap",
        "teredo",
        "virtual",
        "hyper-v",
        "vethernet",
        "vmware",
        "wsl",
        "tap",
        "bluetooth",
        "pseudo",
    ]
    .iter()
    .any(|skip| lower.contains(skip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_adapters_are_left_out() {
        assert!(counted("TP-Link Wireless USB Adapter"));
        assert!(counted("Realtek PCIe GbE Family Controller"));
        assert!(!counted("vEthernet (WSL)"));
        assert!(!counted("Hyper-V Virtual Ethernet Adapter"));
        assert!(!counted("Loopback Pseudo-Interface 1"));
        assert!(!counted("Bluetooth Device (PAN)"));
    }
}
