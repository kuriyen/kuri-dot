//! `kuri-dot STATE`: serves the household kept in STATE as the Kuri Link app
//! `dot`, chat between its people as `chat`, their calendars as `calendar` and
//! their notes as `note`, registered with the home's gateway as a back end.
//!
//! STATE is a folder kuri-dot keeps everything in, and the command line
//! names nothing else, no host included:
//! - `household.sqlite`, the household's log;
//! - `chat.sqlite`, chat's logs;
//! - `calendar.sqlite`, the calendars' logs;
//! - `note.sqlite`, the notes' logs;
//! - `files`, a folder of the files in chat;
//! - `backend.key`, kuri-dot's own key, made at the first start;
//! - `gateway.ticket`, a back-end ticket from the gateway, left there once
//!   by whoever installs kuri-dot. kuri-dot pairs with it and removes it;
//! - `gateway`, the gateway's address, kept from then on and followed as it
//!   moves.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kuri_dot::calendar::{self, CalendarService};
use kuri_dot::chat::{self, ChatService};
use kuri_dot::files::{Folder, sync_dir};
use kuri_dot::follow::Streams;
use kuri_dot::logs::Logs;
use kuri_dot::note::{self, NoteService};
use kuri_dot::service::{APP, Dot};
use kuri_dot::store::Sqlite;
use kuri_link::{Node, PeerAddr, Registration, Relays, Ticket};

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("kuri-dot: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let (Some(state), None) = (args.next(), args.next()) else {
        return Err("usage: kuri-dot STATE".into());
    };
    let state = PathBuf::from(state);
    private_dir(&state).map_err(|e| format!("{}: {e}", state.display()))?;
    let log = Sqlite::open(&state.join("household.sqlite")).map_err(|f| f.to_string())?;
    let dot = Dot::new(Box::new(log)).map_err(|f| f.to_string())?;
    let logs = Logs::open(&state.join("chat.sqlite")).map_err(|e| e.to_string())?;
    let files = Folder::open(&state.join("files")).map_err(|e| e.to_string())?;
    let streams = Streams::default();
    let chats = ChatService::new(Arc::new(logs), files, dot.residents()).sharing(streams.clone());
    tokio::spawn(chats.sweeping());
    let logs = Logs::open(&state.join("calendar.sqlite")).map_err(|e| e.to_string())?;
    let calendars = CalendarService::new(Arc::new(logs), dot.residents(), streams.clone());
    let logs = Logs::open(&state.join("note.sqlite")).map_err(|e| e.to_string())?;
    let notes = NoteService::new(Arc::new(logs), dot.residents(), streams);

    let key_path = state.join("backend.key");
    let gateway_file = state.join("gateway");
    let gateway = find(&gateway_file, &state.join("gateway.ticket"))?;
    let key = kuri_link::load_or_create_key(&key_path)
        .map_err(|e| format!("{}: {e}", key_path.display()))?;
    let node = Node::builder()
        .secret_key(key)
        .relays(Relays::None)
        .serve(APP, dot)
        .serve(chat::APP, chats)
        .serve(calendar::APP, calendars)
        .serve(note::APP, notes)
        .behind_gateway(gateway.addr().clone())
        .bind()
        .await
        .map_err(|e| e.to_string())?;
    let gateway = match gateway {
        Found::Kept(addr) => addr,
        Found::Ticket(ticket, path) => {
            let addr = node
                .pair_gateway(&ticket)
                .await
                .map_err(|e| format!("pairing with the gateway: {e}"))?;
            keep(&gateway_file, &addr)?;
            // The removal is on disk once the folder is: else a power cut
            // could bring the used ticket back, and every start would try it.
            let removed = std::fs::remove_file(&path).and_then(|()| sync_dir(&path));
            removed.map_err(|e| {
                format!(
                    "paired, but removing the used ticket {} failed: {e}; \
                     remove it, or the next start tries it again",
                    path.display()
                )
            })?;
            addr
        }
    };
    eprintln!(
        "serving {APP}, {}, {} and {} as {} through the gateway {}",
        chat::APP,
        calendar::APP,
        note::APP,
        node.id().fmt_short(),
        gateway.id.fmt_short(),
    );

    let mut gateway_at = node.gateway_addr().expect("behind a gateway");
    let mut registration = node.registration().expect("behind a gateway");
    let stop = stopped();
    tokio::pin!(stop);
    let closed = node.closed();
    tokio::pin!(closed);
    let result = loop {
        tokio::select! {
            _ = &mut stop => break Ok(()),
            () = &mut closed => break Err("the endpoint closed by itself".into()),
            // Only a stop ends kuri-dot well. These close only when the
            // node stops by itself, which is a failure, whichever of them
            // is seen first.
            changed = gateway_at.changed() => {
                if changed.is_err() {
                    break Err("the node stopped following the gateway's address".into());
                }
                let now = gateway_at.borrow_and_update().clone();
                if let Err(e) = keep(&gateway_file, &now) {
                    break Err(e);
                }
                eprintln!("the gateway is now at {now}");
            }
            changed = registration.changed() => {
                if changed.is_err() {
                    break Err("the node stopped registering with the gateway".into());
                }
                let now = registration.borrow_and_update().clone();
                eprintln!("{}", registered(&now));
            }
        }
    };
    node.shutdown().await;
    result
}

/// How the gateway is found at start.
enum Found {
    /// By a ticket, at this path, to pair with first.
    Ticket(Box<Ticket>, PathBuf),
    /// At the address kept from before.
    Kept(PeerAddr),
}

impl Found {
    fn addr(&self) -> &PeerAddr {
        match self {
            Found::Ticket(ticket, _) => &ticket.addr,
            Found::Kept(addr) => addr,
        }
    }
}

/// A ticket waiting at `ticket` goes first, since one left there is for
/// pairing again; else the address kept at `file`.
fn find(file: &Path, ticket: &Path) -> Result<Found, String> {
    match std::fs::read_to_string(ticket) {
        Ok(text) => {
            return text
                .trim()
                .parse()
                .map(|t| Found::Ticket(Box::new(t), ticket.to_owned()))
                .map_err(|e| format!("{}: {e}", ticket.display()));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", ticket.display())),
    }
    let text = std::fs::read_to_string(file).map_err(|e| {
        format!(
            "{}: {e}; leave a back-end ticket from the gateway at {} to pair",
            file.display(),
            ticket.display()
        )
    })?;
    text.trim()
        .parse()
        .map(Found::Kept)
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Makes STATE, or keeps it, readable by kuri-dot's user alone: the log
/// says who in the home is under age, and the key is kuri-dot's own.
/// One made here is made so, never open for a moment first; one already
/// there is tightened.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

/// Keeps `addr` in `file`, whole or not at all, and on disk before the
/// ticket it came from is removed: after a power cut, an empty `gateway`
/// with the ticket gone could only be mended by pairing again.
fn keep(file: &Path, addr: &PeerAddr) -> Result<(), String> {
    let mut next = file.as_os_str().to_owned();
    next.push(".next");
    let next = PathBuf::from(next);
    let written = (|| {
        let mut f = std::fs::File::create(&next)?;
        std::io::Write::write_all(&mut f, format!("{addr}\n").as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&next, file)?;
        // The rename itself is on disk once the folder is.
        sync_dir(file)?;
        Ok::<_, std::io::Error>(())
    })();
    written.map_err(|e| format!("{}: {e}", file.display()))
}

fn registered(registration: &Registration) -> String {
    match registration {
        Registration::Registered => "registered with the gateway".into(),
        Registration::Refused(fault) => format!("the gateway refused kuri-dot: {fault}"),
        _ => "not connected to the gateway; dialing it again".into(),
    }
}

/// Finishes on Ctrl-C, or SIGTERM on Unix.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::{keep, private_dir};
    use kuri_link::{NodeKey, PeerAddr};

    #[test]
    fn the_gateways_address_replaces_the_old_one_whole() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("gateway");
        let first = PeerAddr::new(NodeKey::generate().public());
        let second = PeerAddr::new(NodeKey::generate().public());
        keep(&file, &first).unwrap();
        // A longer leftover from a write cut short is replaced, not kept.
        std::fs::write(dir.path().join("gateway.next"), "x".repeat(4096)).unwrap();
        keep(&file, &second).unwrap();
        let kept: PeerAddr = std::fs::read_to_string(&file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(kept, second);
        assert!(!dir.path().join("gateway.next").exists());
    }

    #[cfg(unix)]
    #[test]
    fn state_is_made_private_and_kept_so() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let made = dir.path().join("a").join("state");
        private_dir(&made).unwrap();
        assert_eq!(mode(&made), 0o700, "made private");
        let open = dir.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        private_dir(&open).unwrap();
        assert_eq!(mode(&open), 0o700, "tightened");
    }
}
