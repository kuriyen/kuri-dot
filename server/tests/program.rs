//! The `kuri-dot` program behind a real gateway: it pairs from a ticket left
//! in its state once, keeps the gateway's address, and refuses the household
//! to every device the gateway forwards, a person's included.

use std::net::{Ipv4Addr, SocketAddr};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use kuri_dot::fault::{Code, Fault};
use kuri_dot::service::{APP, STATE};
use kuri_link::{
    CallError, Gateway, Node, Pairing, PeerAddr, PeerSet, Person, Relays, Scope, Value,
};

const MINUTE: Duration = Duration::from_secs(60);

fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

/// Kills the program when the test ends, passed or not.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(state: &std::path::Path) -> Running {
    Running(
        Command::new(env!("CARGO_BIN_EXE_kuri-dot"))
            .arg(state)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("kuri-dot starts"),
    )
}

/// kuri-dot's answer to `ana` asking for the household, once kuri-dot is
/// the one answering.
async fn refusal(ana: &Node, at: &PeerAddr, dot: &mut Running) -> Fault {
    loop {
        let answer = match ana.connect(at.clone(), APP).await {
            Ok(conn) => conn.call(STATE, Value::Map(vec![])).await,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        match answer {
            Ok(v) => panic!("a person's device read the household: {v:?}"),
            Err(CallError::Fault(fault)) => {
                if let Some(fault) = Fault::parse(&fault.message) {
                    return fault;
                }
            }
            Err(_) => {}
        }
        assert!(
            dot.0.try_wait().unwrap().is_none(),
            "kuri-dot stopped by itself"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_pairs_once_and_gives_no_device_the_household() {
    tokio::time::timeout(Duration::from_secs(60), async {
        let gateway = Gateway::new(PeerSet::default());
        let phones = Pairing::new(PeerSet::default());
        let gateway_node = Node::builder()
            .relays(Relays::None)
            .bind_addr(loopback())
            .pairing(phones.clone())
            .gateway(gateway.clone())
            .bind()
            .await
            .unwrap();
        let at = gateway_node.bound_addr();

        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        // Open to others, whatever the umask, so that the test sees
        // kuri-dot tighten it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(
            state.join("gateway.ticket"),
            format!("{}\n", gateway.pairing().issue(at.clone(), MINUTE)),
        )
        .unwrap();
        let mut dot = start(&state);

        let ana = Node::builder()
            .relays(Relays::None)
            .bind_addr(loopback())
            .bind()
            .await
            .unwrap();
        let person = Person::new("ana").unwrap();
        ana.pair(&phones.issue_for(at.clone(), MINUTE, Scope::all(), Some(person)))
            .await
            .unwrap();

        // Until kuri-dot registers, the gateway says `dot` is not served;
        // after, kuri-dot itself refuses.
        let refused = refusal(&ana, &at, &mut dot).await;
        assert_eq!(refused.code, Code::NotSetup);

        // Paired: the ticket is gone and the address kept, so a restart
        // with the same command line finds the gateway again. kuri-dot
        // answers as soon as it registers, which may be before it has
        // written either, so the test waits for both.
        while state.join("gateway.ticket").exists() || !state.join("gateway").exists() {
            assert!(
                dot.0.try_wait().unwrap().is_none(),
                "kuri-dot stopped by itself"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(state.join("household.sqlite").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&state).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "STATE is kuri-dot's alone");
        }
        drop(dot);
        dot = start(&state);
        let refused = refusal(&ana, &at, &mut dot).await;
        assert_eq!(refused.code, Code::NotSetup);
    })
    .await
    .expect("within a minute");
}
