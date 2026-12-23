//! Account authentication and mail transport boundaries.

pub mod credentials;

/// TLS-only, bounded IMAP connection and authentication.
pub mod imap;

mod tls;

/// Typed MIME construction; only explicit submission sends frozen message bytes.
pub mod compose;

/// Plain text as a page.
pub mod page;

/// Marks and lists in a message being written.
pub mod rich;

/// Required-TLS SMTP submission of immutable MIME, with explicit ambiguity results.
pub mod smtp;

/// External-browser public-client OAuth and bounded token exchange.
pub mod oauth;

/// Shared password access and serialized encrypted OAuth refresh lifecycle.
pub mod auth;

/// Images from the web that the reader of a message explicitly asked for.
pub mod web_images;

/// Pictures that people chose for their address, looked up only if the user wants that.
pub mod faces;
