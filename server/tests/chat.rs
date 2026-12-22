//! The `kuri-dot` program behind a real gateway: setup writes the household,
//! two people's devices talk through it, and all of it is there after a
//! restart. A preview page reads none of it.

mod common;

use std::time::Duration;

use common::{MINUTE, Running, loopback, start};
use kuri_dot::chat::{APP, DIRECT, MESSAGES, SAY};
use kuri_dot::household::Change;
use kuri_dot::service::{self, WriteArgs};
use kuri_dot_chat::api::{ConversationView, Direct, MessagePage, MessageView, Messages, Say};
use kuri_dot_chat::{Block, Code, Fault};
use kuri_link::{
    CallError, Gateway, Given, Household, Node, PairedAs, Pairing, PeerAddr, PeerSet, Person,
    Relays, Role, Scope, from_value, to_value,
};

async fn node() -> Node {
    Node::builder()
        .relays(Relays::None)
        .bind_addr(loopback())
        .bind()
        .await
        .unwrap()
}

/// `asker`'s answer from `app`, asked again until kuri-dot is there to give
/// one: it takes a moment to start, and to be known to the gateway.
async fn ask<A: serde::Serialize, T: serde::de::DeserializeOwned>(
    asker: &Node,
    at: &PeerAddr,
    app: &str,
    method: &str,
    args: &A,
    program: &mut Running,
) -> Result<T, Fault> {
    loop {
        if let Ok(conn) = asker.connect(at.clone(), app).await {
            match conn.call(method, to_value(args).unwrap()).await {
                Ok(value) => return Ok(from_value(value).unwrap()),
                Err(CallError::Fault(fault)) => {
                    if let Some(fault) = Fault::parse(&fault.message) {
                        return Err(fault);
                    }
                }
                Err(_) => {}
            }
        }
        assert!(
            program.0.try_wait().unwrap().is_none(),
            "kuri-dot stopped by itself"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_talk_and_it_is_kept() {
    tokio::time::timeout(MINUTE, async {
        let household = Household::new();
        household
            .set(Given::from_words(2, ["ana=owner", "bo=minor"]).unwrap())
            .unwrap();
        let phones = Pairing::new(PeerSet::default().with_household(household));
        let gateway = Gateway::new(PeerSet::default());
        let gateway_node = Node::builder()
            .relays(Relays::None)
            .bind_addr(loopback())
            .pairing(phones.clone())
            .gateway(gateway.clone())
            .bind()
            .await
            .unwrap();
        let at = gateway_node.bound_addr();
        let pair = async |paired: PairedAs| {
            let device = node().await;
            let ticket = phones.issue_as(at.clone(), MINUTE, Scope::all(), paired);
            device.pair(&ticket).await.unwrap();
            device
        };
        let person = |name: &str| Some(Person::new(name).unwrap());
        let setup = pair(PairedAs::Service(Person::new("setup").unwrap())).await;
        let ana = pair(PairedAs::device(Role::App, person("ana"))).await;
        let bo = pair(PairedAs::device(Role::Page, person("bo"))).await;
        let preview = pair(PairedAs::device(Role::Preview, person("ana"))).await;

        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("gateway.ticket"),
            gateway.pairing().issue(at.clone(), MINUTE).to_string(),
        )
        .unwrap();
        let mut program = start(&state);
        for (after, name) in ["ana", "bo"].into_iter().enumerate() {
            let write = WriteArgs {
                after: after as u64,
                change: Change::AddPerson {
                    person: name.parse().unwrap(),
                    minor: name == "bo",
                    owner: name == "ana",
                },
            };
            let _: service::Written = ask(
                &setup,
                &at,
                service::APP,
                service::WRITE,
                &write,
                &mut program,
            )
            .await
            .unwrap();
        }

        let with = Direct {
            with: "bo".parse().unwrap(),
        };
        let direct: ConversationView = ask(&ana, &at, APP, DIRECT, &with, &mut program)
            .await
            .unwrap();
        let say = Say {
            conversation: direct.id.clone(),
            id: "m1".parse().unwrap(),
            blocks: vec![Block::Text {
                text: "飯好了".into(),
            }],
            reply_to: None,
        };
        let said: MessageView = ask(&ana, &at, APP, SAY, &say, &mut program).await.unwrap();

        let messages = Messages {
            conversation: direct.id,
            thread: None,
            before: None,
            after: None,
            limit: None,
        };
        let heard: MessagePage = ask(&bo, &at, APP, MESSAGES, &messages, &mut program)
            .await
            .unwrap();
        assert_eq!(heard.messages, [said]);
        let refused: Result<MessagePage, Fault> =
            ask(&preview, &at, APP, MESSAGES, &messages, &mut program).await;
        assert_eq!(refused.unwrap_err().code, Code::NotMember);

        while !state.join("gateway").exists() || state.join("gateway.ticket").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        drop(program);
        let mut program = start(&state);
        let kept: MessagePage = ask(&bo, &at, APP, MESSAGES, &messages, &mut program)
            .await
            .unwrap();
        assert_eq!(kept, heard);
    })
    .await
    .expect("within a minute");
}
