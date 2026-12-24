//! Building blocks the rest of Bloogla uses everywhere.
//!
//! - `console`: what a person sees in the terminal window (start screen, news, problems)
//! - `cloudflare`: Cloudflare's addresses, to find visitors' own behind it
//! - `config`: settings read from `BLOOGLA_*` environment variables
//! - `state`: `AppState`, what every request handler can reach
//! - `models`: shared data types (Post, Tag, Role, `CurrentUser`...)
//! - `security`: password hashing, random tokens
//! - `secrets`: encrypting secrets stored in the database (key in data/secret.key)
//! - `totp`: two-factor login codes from authenticator apps

pub mod cloudflare;
pub mod config;
pub mod console;
pub mod models;
pub mod secrets;
pub mod security;
pub mod state;
pub mod totp;
