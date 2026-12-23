//! kuri-dot's service: a home's accounts, starting with its household
//! (`household`), kept in a numbered log (`store`) and served as the Kuri
//! Link app `dot` (`service`); and chat between its people, kept in logs of
//! its own (`logs`) and served as the app `chat` (`chat`, `follow`).

pub mod chat;
pub mod fault;
pub mod files;
pub mod follow;
pub mod home;
pub mod household;
pub mod logs;
#[cfg(test)]
mod samples;
pub mod service;
pub mod store;
pub mod transfer;
