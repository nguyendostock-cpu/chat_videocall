//! Network transport layer: WSS (`rustls`), HTTP/2 (`reqwest`), backoff & ACK batching.

pub mod ack_batcher;
pub mod backoff;
pub mod http_client;
pub mod ws_client;
