//! `MessageBroker` trait and bounded `InProcessBroker` implementation (`WP-01`, `ADR-001`).
//!
//! Abstracts real-time fanout and revocation delivery so GĐ1–GĐ3 runs in-process with zero
//! external broker RAM overhead while GĐ4 can swap in a NATS `JetStream` adapter behind the same
//! trait boundary without changing domain logic.

mod domain;
mod in_process;

pub use domain::{
    BrokerEvent, BrokerMessage, BrokerRecvError, BrokerSubscription, BrokerTopic,
    DEFAULT_TOPIC_CAPACITY, MAX_TOPIC_CAPACITY, MIN_TOPIC_CAPACITY, MessageBroker,
    SessionRevokedSignal,
};
pub use in_process::InProcessBroker;

#[cfg(test)]
mod tests;
