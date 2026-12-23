//! Helper socket service + client.

pub mod client;
pub mod framing;
pub mod portfile;
pub mod protocol;
pub mod server;

pub use client::SocketClient;
pub use protocol::{
    classify_prompt, AskPassRequest, PromptKind, Response, SeqEditorRequest, DOMAIN_ASK_PASS, DOMAIN_CLI,
    DOMAIN_EDITOR, DOMAIN_SEQ_EDITOR, READY,
};
pub use server::{DomainHandler, SocketService};
