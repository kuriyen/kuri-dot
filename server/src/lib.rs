//! kuri-dot's service: a home's accounts, starting with its household
//! (`household`), kept in a numbered log (`store`) and served as the Kuri
//! Link app `dot` (`service`); chat between its people, served as the app `chat`
//! (`chat`); their calendars, served as `calendar` (`calendar`); and their
//! notes, served as `note` (`note`). Those three are kept in logs of their own
//! (`logs`), are for whom the household says (`home`), and tell of what
//! changes on streams (`follow`).

pub mod calendar;
pub mod chat;
pub mod fault;
pub mod files;
pub mod follow;
pub mod home;
pub mod household;
pub mod logs;
pub mod note;
#[cfg(test)]
mod samples;
pub mod service;
pub mod store;
pub mod transfer;
