#![allow(dead_code)]

use crate::browser::ledger::{Incoming, Outgoing, OwnStream, VaultBinding};
use crate::browser::DeviceId;

use super::{Account, Request, Status};

pub(super) enum Command {
    Account(Request),
    Poke,
    Upload(Outgoing),
    Cursors {
        own: Option<(DeviceId, u64)>,
        peers: Vec<(DeviceId, u64)>,
    },
    Reenroll {
        rebind: bool,
    },
    PendingCount(usize),
    WakeAfterMs(u64),
    Shutdown,
}

pub(super) enum Event {
    VaultLoaded(VaultBinding),
    Received(Vec<Incoming>),
    Acked(u64),
    Enrolled {
        bound_to: String,
        device: DeviceId,
    },
    Reenrolled {
        bound_to: String,
        new: DeviceId,
        old: DeviceId,
        old_retired: bool,
        all_rows: bool,
    },
    OwnStream {
        own: OwnStream,
        digest_mismatch: bool,
    },
    AccountInfo(Account),
    Status(Status),
}
